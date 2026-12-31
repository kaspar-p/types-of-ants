use ant_host_agent::{
    installation::{mark_last_good, AGENT_SERVICE_ID},
    make_routes,
    state::AntHostAgentState,
    systemd::{rollback::ensure_rollback_unit, slice::SLICE_NAME},
};
use ant_library::sd::writer::ServiceDiscoveryWriter;
use std::{fs, path::PathBuf, sync::Arc, time::Duration};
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
        // Every Docker project's run.sh runs the snap's.
        compose: Arc::new(ant_host_agent::compose::DockerCompose {
            bin: PathBuf::from("/snap/bin/docker-compose"),
        }),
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
        // spiffe-helper asks the agent at once, which answers in a second or two.
        identity_wait: Duration::from_secs(60),
    };

    info!("Init directory: {}", state.archive_root_dir.display());
    fs::create_dir_all(&state.archive_root_dir)
        .unwrap_or_else(|_| panic!("Failed mkdir: {}", state.archive_root_dir.display()));
    info!("Init directory: {}", state.install_root_dir.display());
    fs::create_dir_all(&state.install_root_dir)
        .unwrap_or_else(|_| panic!("Failed mkdir: {}", state.install_root_dir.display()));

    info!("Initializing routes...");
    let api = make_routes(state.clone()).expect("init api");

    let mut telemetry = ant_library::metrics::Telemetry::new("ant-host-agent");
    // spire-agent's data, beside the agent's own PERSIST_DIR.
    let agent_data = PathBuf::from(dotenv::var("PERSIST_DIR").expect("No PERSIST_DIR variable."))
        .parent()
        .expect("PERSIST_DIR has a parent")
        .join(ant_library::identity::NOTARY_AGENT_SERVICE_ID)
        .join("data")
        .join("agent-data.json");
    let certificates = ant_host_agent::certificates::Certificates::new(
        state.credstore_dir.clone(),
        state.install_root_dir.clone(),
        agent_data,
    );
    telemetry
        .register_shared(|registry| registry.register_collector(Box::new(certificates.clone())));
    certificates.spawn();
    let api = telemetry.instrument(api);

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
        error!("ANT-ERR-027: Failed to scan for existing typesofants services: {scan:#}");
    }
    if let Err(e) = ant_host_agent::systemd::scan::register_agent(&state).await {
        error!("ANT-ERR-219: Failed to register ant-host-agent itself with Consul: {e:#}");
    }
    if let Err(slice) = slice {
        error!("ANT-ERR-028: Failed to ensure {SLICE_NAME} exists: {slice:#}");
    }

    info!("Starting server...");
    let port = dotenv::var("PRIMARY_PORT")
        .expect("Could not find PRIMARY_PORT environment variable")
        .parse::<u16>()
        .expect("PRIMARY_PORT environment variable needs to be a valid port!");

    debug!(
        "Starting [{}] server on [{port}]...",
        ant_library::get_mode()
    );
    let listener = ant_library::serve::listener(port)
        .await
        .unwrap_or_else(|e| panic!("failed to listen on {port}: {e:#}"));

    // Only mutual TLS, as machine.<host>, to the callers its anthill.json names: it serves nothing
    // until it has its certificate.
    let files = ant_host_agent::routes::service::own_identity(&state)
        .await
        .expect("the agent's identity unit");
    telemetry
        .serve_as(Some(files.clone()))
        .await
        .expect("failed to serve metrics");
    let mtls = ant_library::tls::serving_as(files).expect("reading the agent's anthill.json");

    // Listening, with its certificate: this version is one the rollback can go back to.
    started(&state).await;
    info!("Serving mutual TLS");
    ant_library::serve::serve_mtls(listener, api, mtls)
        .await
        .expect("server failed");
}

/// Marks the installation this agent runs from as `last-good`, and writes the rollback unit that
/// runs it again when a later version fails. An agent run from elsewhere, like a temporary one
/// installing a host's first, isn't an installation to go back to.
async fn started(state: &AntHostAgentState) {
    let service_dir = state.install_root_dir.join(AGENT_SERVICE_ID);
    // The kernel resolved `current` when systemd changed into it: this is the installation.
    match std::env::current_dir() {
        Ok(installation) if installation.starts_with(&service_dir) => {
            if let Err(e) = mark_last_good(&service_dir, &installation) {
                error!(
                    "ANT-ERR-181: failed to mark {} last-good: {e:#}",
                    installation.display()
                );
            }
        }
        Ok(elsewhere) => info!("Running from {}, not an installation", elsewhere.display()),
        Err(e) => error!(
            "ANT-ERR-182: no working directory: {}",
            ant_library::errors::chain(&e)
        ),
    }
    if let Err(e) = ensure_rollback_unit(state.systemd.as_ref(), &state.unit_dir).await {
        error!("ANT-ERR-183: failed to write the rollback unit: {e:#}");
    }
}
