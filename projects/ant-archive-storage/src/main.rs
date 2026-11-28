use std::{net::SocketAddr, path::PathBuf};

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

    let port: u16 = dotenv::var("PORT")
        .expect("PORT environment variable not found")
        .parse()
        .expect("PORT was not u16");

    let mut telemetry = ant_library::metrics::Telemetry::new("ant-archive-storage");
    let metrics = telemetry.register(ant_archive_storage::metrics::Metrics::register);
    let state = ant_archive_storage::AntArchiveStorageState::new(root_dir, metrics);

    let app = ant_archive_storage::make_routes(state, &telemetry).expect("failed to init api");
    telemetry.serve().await.expect("failed to serve metrics");
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    debug!(
        "Starting [{}] server on [{addr}]...",
        ant_library::get_mode(),
    );
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect(format!("failed to bind server to {port}").as_str());
    axum::serve(listener, app).await.expect("server failed");
}
