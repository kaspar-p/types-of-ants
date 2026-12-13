use std::{fs::create_dir_all, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use ant_archive_client::AntArchiveClient;
use ant_backing_it_up::{
    metrics::Metrics, record_latest_backups, state::AntBackingItUpState,
    storage_client::AntBackingItUpStorageClient, BackupRequest,
};
use ant_fs_client::{AntFsClient, AntFsHostPorts};
use ant_library::sd::reader::ServiceDiscovery;
use anyhow::Context;
use stdext::prelude::DurationExt;
use tokio::time::sleep;
use tracing::{debug, error, info};

#[tokio::main]
async fn main() {
    ant_library::set_global_logs("ant-backing-it-up");

    debug!("Setting up state...");

    let persist_dir = dotenv::var("PERSIST_DIR").expect("No PERSIST_DIR environment variable!");
    let root_path = dotenv::var("ANT_BACKING_IT_UP_ROOT_PATH")
        .expect("No ANT_BACKING_IT_UP_ROOT_PATH environment variable!");

    let root_dir = PathBuf::from(persist_dir).join(root_path);
    create_dir_all(&root_dir).expect("failed to create root dir");

    let sd = Arc::new(ServiceDiscovery::new(
        dotenv::var("ANT_MATCHMAKER_HTTP_PORT")
            .expect("No ANT_MATCHMAKER_HTTP_PORT variable.")
            .parse::<u16>()
            .expect("port was not u16"),
        ant_library::sd::Role::from_env().expect("role from TYPESOFANTS_ENV"),
    ));

    let db = AntBackingItUpStorageClient::connect_discovered(&sd)
        .await
        .expect("db connection failed");

    let ant_fs_host_ports = serde_json::from_str::<AntFsHostPorts>(
        &dotenv::var("ANT_FS_HOST_PORTS").expect("no ANT_FS_HOST_PORTS variable"),
    )
    .expect("malformed ANT_FS_HOST_PORTS");

    let ant_fs = AntFsClient::new(
        ant_fs_host_ports[0].url.split(":").collect::<Vec<&str>>()[0],
        ant_fs_host_ports[0].url.split(":").collect::<Vec<&str>>()[1]
            .parse::<u16>()
            .unwrap(),
        ant_library::secret::load_secret("ant_fs_client_creds")
            .unwrap()
            .split("\n")
            .collect::<Vec<&str>>()[0]
            .split(":")
            .collect::<Vec<&str>>()[0]
            .to_string(),
        ant_library::secret::load_secret("ant_fs_client_creds")
            .unwrap()
            .split("\n")
            .collect::<Vec<&str>>()[0]
            .split(":")
            .collect::<Vec<&str>>()[1]
            .to_string(),
        ant_fs_host_ports[0].tls,
    );

    let token = ant_library::secret::load_secret("ant_archive_token")
        .context("no ant_archive_token found")
        .unwrap();
    let ant_archive = AntArchiveClient::new(sd.clone(), token);

    let mut telemetry = ant_library::metrics::Telemetry::new("ant-backing-it-up");
    let metrics = telemetry.register(Metrics::register);
    if let Err(e) = record_latest_backups(&ant_archive, &metrics).await {
        error!(
            "ANT-ERR-164: no last backup timestamp until the next backup: {}",
            ant_library::errors::chain(&e)
        );
    }

    let hand_token = ant_library::secret::load_secret("ant_db_hand_token")
        .context("no ant_db_hand_token found")
        .unwrap();

    let state = AntBackingItUpState {
        sd: sd.clone(),
        root_dir,
        db,
        ant_fs,
        ant_archive,
        metrics,
        http: reqwest::Client::new(),
        hand_token,
    };

    let app = ant_backing_it_up::make_routes(state).expect("failed to init api");
    let app = telemetry.instrument(app);
    telemetry.serve().await.expect("failed to serve metrics");

    let primary_port: u16 = dotenv::var("PRIMARY_PORT")
        .expect("PRIMARY_PORT environment variable not found")
        .parse()
        .expect("PRIMARY_PORT was not u16");

    let addr = SocketAddr::from(([0, 0, 0, 0], primary_port));
    debug!(
        "Starting [{}] server on [{}]...",
        ant_library::get_mode(),
        addr.to_string()
    );
    let listener = ant_library::serve::listener(primary_port)
        .await
        .unwrap_or_else(|e| panic!("failed to listen on {primary_port}: {e:#}"));

    // The backups stop with the process, once the server has drained.
    tokio::spawn(async move {
        let client = reqwest::Client::new();

        loop {
            info!("Creating periodic backup...");

            for project in ant_backing_it_up::SOURCE_PROJECTS {
                let res = client
                    .post(format!("http://{}:{}/backup", addr.ip(), addr.port()))
                    .json(&BackupRequest {
                        source_project: project.to_string(),
                    })
                    .send()
                    .await;

                match res {
                    Ok(res) => {
                        info!("backup {} status: {}", project, res.status());
                    }
                    Err(e) => {
                        error!(
                            "ANT-ERR-013: backup {} failed: {}",
                            project,
                            ant_library::errors::chain(&e)
                        );
                    }
                }
            }

            sleep(Duration::ZERO.add_hours(1)).await;
        }
    });

    ant_library::serve::serve(listener, app)
        .await
        .expect("server failed");
}
