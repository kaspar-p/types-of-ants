use std::path::PathBuf;

use tracing::debug;

#[tokio::main]
async fn main() {
    ant_library::set_global_logs("ant-archive-storage");

    debug!("Setting up state...");

    let persist_dir = dotenv::var("PERSIST_DIR").expect("No PERSIST_DIR environment variable!");
    let root_dir = PathBuf::from(persist_dir);

    tokio::fs::create_dir_all(root_dir.join("blobs"))
        .await
        .expect("failed to create blobs directory");

    let port: u16 = dotenv::var("PRIMARY_PORT")
        .expect("PRIMARY_PORT environment variable not found")
        .parse()
        .expect("PRIMARY_PORT was not u16");

    let mut telemetry = ant_library::metrics::Telemetry::new("ant-archive-storage");
    let metrics = telemetry.register(ant_archive_storage::metrics::Metrics::register);
    let state = ant_archive_storage::AntArchiveStorageState::load(root_dir, metrics)
        .await
        .expect("failed to count the blobs on disk");

    let app = ant_archive_storage::make_routes(state, &telemetry).expect("failed to init api");
    telemetry.serve().await.expect("failed to serve metrics");
    debug!(
        "Starting [{}] server on [{port}]...",
        ant_library::get_mode(),
    );
    let listener = ant_library::serve::listener(port)
        .await
        .unwrap_or_else(|e| panic!("failed to listen on {port}: {e:#}"));
    ant_library::serve::serve(listener, app)
        .await
        .expect("server failed");
}
