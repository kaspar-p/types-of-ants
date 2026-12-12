use ant_host_agent::{make_routes, state::AntHostAgentState, systemd::slice::SLICE_NAME};
use ant_library::sd::writer::ServiceDiscoveryWriter;
use std::{fs, net::SocketAddr, path::PathBuf, sync::Arc};
use tracing::{debug, error, info, instrument};

#[tokio::main]
#[instrument(name = "ant_host_agent")]
async fn main() {
    ant_library::set_global_logs("ant-host-agent");

    info!("Initializing state...");
    let state = AntHostAgentState {
        sd: Arc::new(ServiceDiscoveryWriter::new(
            dotenv::var("ANT_MATCHMAKER_HTTP_PORT")
                .expect("No ANT_MATCHMAKER_HTTP_PORT variable.")
                .parse()
                .expect("ANT_MATCHMAKER_HTTP_PORT was not u16"),
        )),
        systemd: Arc::new(ant_host_agent::systemd::DbusSystemd),
        archive_root_dir: PathBuf::from(
            dotenv::var("PERSIST_DIR").expect("No PERSIST_DIR variable."),
        )
        .join("fs")
        .join("archives"),
        install_root_dir: PathBuf::from(
            dotenv::var("ANT_HOST_AGENT_INSTALL_ROOT_DIR")
                .expect("No ANT_HOST_AGENT_INSTALL_ROOT_DIR variable."),
        ),
        credstore_dir: PathBuf::from("/etc/credstore/typesofants"),
        unit_dir: PathBuf::from("/etc/systemd/system"),
    };

    info!("Init directory: {}", state.archive_root_dir.display());
    fs::create_dir_all(&state.archive_root_dir)
        .unwrap_or_else(|_| panic!("Failed mkdir: {}", state.archive_root_dir.display()));
    info!("Init directory: {}", state.install_root_dir.display());
    fs::create_dir_all(&state.install_root_dir)
        .unwrap_or_else(|_| panic!("Failed mkdir: {}", state.install_root_dir.display()));

    info!("Initializing routes...");
    let api = make_routes(state.clone()).expect("init api");

    let telemetry = ant_library::metrics::Telemetry::new("ant-host-agent");
    let api = telemetry.instrument(api);
    telemetry.serve().await.expect("failed to serve metrics");

    info!("Evicting old installations...");
    ant_host_agent::eviction::evict_all(&state).await;

    let scan_handle = {
        info!("Reading systemd status to get current list of services...");
        let state2 = state.clone();
        tokio::task::spawn(ant_host_agent::systemd::scan::find_active_services(state2))
    };

    let slice_handle = {
        info!("Ensuring {SLICE_NAME} exists.");
        let state2 = state.clone();
        tokio::task::spawn(async move {
            ant_host_agent::systemd::slice::ensure_slice(
                state2.systemd.as_ref(),
                &state2.archive_root_dir,
            )
            .await
        })
    };

    let (slice, scan) = tokio::try_join!(slice_handle, scan_handle).expect("join error");
    if let Err(scan) = scan {
        error!("ANT-ERR-027: Failed to scan for existing typesofants services: {scan}");
    }
    if let Err(slice) = slice {
        error!("ANT-ERR-028: Failed to ensure {SLICE_NAME} exists: {slice}");
    }

    info!("Starting server...");
    let port = dotenv::var("PORT")
        .expect("Could not find PORT environment variable")
        .parse::<u16>()
        .expect("PORT environment variable needs to be a valid port!");

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    debug!(
        "Starting [{}] server on [{}]...",
        ant_library::get_mode(),
        addr.to_string()
    );
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|_| panic!("failed to bind to {port}"));

    axum::serve(listener, api).await.expect("server failed");
}
