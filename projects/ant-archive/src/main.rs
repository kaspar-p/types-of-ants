use std::{sync::Arc, time::Duration};

use ant_archive_db::AntArchiveDb;
use ant_library::{rng::SystemRng, sd::reader::ServiceDiscovery};
use tokio::time::sleep;
use tracing::{debug, error, info};

#[tokio::main]
async fn main() {
    ant_library::set_global_logs("ant-archive");

    debug!("Setting up state...");

    let port: u16 = dotenv::var("PORT")
        .expect("PORT not set")
        .parse()
        .expect("PORT was not u16");

    let matchmaker_port: u16 = dotenv::var("ANT_MATCHMAKER_HTTP_PORT")
        .expect("ANT_MATCHMAKER_HTTP_PORT not set")
        .parse()
        .expect("ANT_MATCHMAKER_HTTP_PORT was not u16");

    let sd = Arc::new(ServiceDiscovery::new(
        matchmaker_port,
        ant_library::sd::Role::from_env().expect("role from TYPESOFANTS_ENV"),
    ));

    let db = AntArchiveDb::connect_discovered(sd.clone())
        .await
        .expect("failed to connect to ant-archive-db");

    let mut telemetry = ant_library::metrics::Telemetry::new("ant-archive");
    let metrics = telemetry.register(ant_archive::metrics::Metrics::register);

    // Dev runs one storage node, so it sets 1.
    let replication_factor: i32 = match dotenv::var("ANT_ARCHIVE_REPLICATION_FACTOR") {
        Ok(factor) => factor
            .parse()
            .expect("ANT_ARCHIVE_REPLICATION_FACTOR was not a number"),
        Err(_) => ant_archive::DEFAULT_REPLICATION_FACTOR,
    };
    assert!(
        replication_factor >= 1,
        "ANT_ARCHIVE_REPLICATION_FACTOR must be at least 1"
    );

    let state = ant_archive::AntArchiveState {
        chunk_size: 1024 * 1024 * 4, // 4mb
        replication_factor,
        db,
        sd,
        rng: Arc::new(SystemRng),
        metrics,
        vacuum_grace: chrono::Duration::hours(1),
        instance_id: format!(
            "ant-archive-{}",
            base16ct::lower::encode_string(&rand::random::<[u8; 8]>())
        ),
    };

    let vacuum_state = state.clone();
    tokio::spawn(async move {
        loop {
            // Cheap when nothing has changed, since the vacuum skips itself.
            match ant_archive::routes::vacuum::vacuum(&vacuum_state).await {
                Ok(report) if report.skipped => debug!("Vacuum skipped, no new activity"),
                Ok(report) => info!("Vacuumed: {report:?}"),
                Err(e) => error!("ANT-ERR-149: vacuum failed: {e:?}"),
            }

            sleep(Duration::from_secs(10 * 60)).await;
        }
    });

    let app = ant_archive::make_routes(state);

    let app = telemetry.instrument(app);
    telemetry.serve().await.expect("failed to serve metrics");
    debug!(
        "Starting [{}] server on [{port}]...",
        ant_library::get_mode()
    );
    // The vacuum stops with the process, once the server has drained.
    let listener = ant_library::serve::listener(port)
        .await
        .unwrap_or_else(|e| panic!("failed to listen on {port}: {e:#}"));
    ant_library::serve::serve(listener, app)
        .await
        .expect("server failed");
}
