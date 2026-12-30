use std::{fs::create_dir_all, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use ant_archive_client::AntArchiveClient;
use ant_backing_it_up::{
    metrics::Metrics,
    record_latest_backups,
    state::AntBackingItUpState,
    storage_nodes::{Retry, StorageNodes},
    ArchiveBucket, BackupRequest, Destination, BACKUP_BUCKET,
};
use ant_library::sd::reader::ServiceDiscovery;
use ant_library::secret::format::{HostUserPasswords, Text};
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

    let token = ant_library::secret::load_secret("ant_archive_token")
        .and_then(|secret| secret.parse::<Text>())
        .context("no ant_archive_token found")
        .unwrap()
        .0;
    let ant_archive = ArchiveBucket {
        client: AntArchiveClient::new(sd.clone(), token, ant_library::tls::Files::from_env()),
        bucket: BACKUP_BUCKET,
    };

    let storage_nodes = StorageNodes::new(
        sd.clone(),
        ant_library::tls::Files::from_env(),
        ant_library::secret::load_secret("ant_backing_it_up_storage_client_auths")
            .and_then(|secret| secret.parse::<HostUserPasswords>())
            .context("no ant_backing_it_up_storage_client_auths found")
            .unwrap(),
        dotenv::var("ANT_BACKING_IT_UP_AGE_RECIPIENT")
            .expect("No ANT_BACKING_IT_UP_AGE_RECIPIENT variable!")
            .parse::<age::pq::Recipient>()
            .expect("ANT_BACKING_IT_UP_AGE_RECIPIENT is not an age recipient"),
        Retry::BACKUPS,
        ant_library::env::replication_factor("ANT_BACKING_IT_UP_REPLICATION_FACTOR"),
    );

    let mut telemetry = ant_library::metrics::Telemetry::new("ant-backing-it-up");
    let metrics = telemetry.register(Metrics::register);
    // An empty list without Consul: the timestamps then start with each database's next backup.
    let databases = sd.databases().await.unwrap_or_else(|e| {
        error!("ANT-ERR-213: listing the databases in Consul: {e:#}");
        vec![]
    });
    if let Err(e) =
        record_latest_backups(&ant_archive, Destination::AntArchive, &metrics, &databases).await
    {
        error!(
            "ANT-ERR-164: no last backup timestamp until the next backup: {}",
            ant_library::errors::chain(&e)
        );
    }
    if let Err(e) = record_latest_backups(
        &storage_nodes,
        Destination::StorageNodes,
        &metrics,
        &databases,
    )
    .await
    {
        error!(
            "ANT-ERR-164: no last backup timestamp until the next backup: {}",
            ant_library::errors::chain(&e)
        );
    }

    let state = AntBackingItUpState {
        sd: sd.clone(),
        root_dir,
        ant_archive,
        storage_nodes,
        metrics,
        identity: ant_library::tls::Files::from_env(),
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

    // The backups stop with the process, once the server has drained. Every database in Consul
    // each hour, so a new one is backed up from its first hour. It posts to its own port as
    // itself, which its anthill.json admits alone.
    let backup_sd = sd.clone();
    let identity = ant_library::tls::Files::from_env();
    tokio::spawn(async move {
        loop {
            info!("Creating periodic backup...");
            // Built each hour, from the certificate as it is after any renewal.
            let (client, base) = match ant_library::http::own(primary_port, identity.as_ref()) {
                Ok(own) => own,
                Err(e) => {
                    error!("ANT-ERR-231: no client to its own port: {e:#}");
                    sleep(Duration::ZERO.add_hours(1)).await;
                    continue;
                }
            };

            let databases = backup_sd.databases().await.unwrap_or_else(|e| {
                error!("ANT-ERR-213: listing the databases in Consul: {e:#}");
                vec![]
            });
            for project in databases {
                let res = client
                    .post(format!("{base}/backup"))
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
