use std::{fs::create_dir_all, path::PathBuf};

use tracing::debug;

#[tokio::main]
async fn main() {
    ant_library::set_global_logs("ant-fs");

    debug!("Setting up state...");

    let persist_dir = dotenv::var("PERSIST_DIR").expect("No PERSIST_DIR environment variable!");
    let root_path =
        dotenv::var("ANT_FS_ROOT_PATH").expect("No ANT_FS_ROOT_PATH environment variable!");

    let root_dir = PathBuf::from(persist_dir).join(root_path);
    create_dir_all(&root_dir).expect("root dir creation");

    let app = ant_fs::make_routes(root_dir).expect("failed to init api");

    let port: u16 = dotenv::var("PRIMARY_PORT")
        .expect("PRIMARY_PORT environment variable not found")
        .parse()
        .expect("PRIMARY_PORT was not u16");

    debug!(
        "Starting [{}] server on [{port}]...",
        ant_library::get_mode()
    );
    let listener = ant_library::serve::listener(port)
        .await
        .unwrap_or_else(|e| panic!("failed to listen on {port}: {e:#}"));
    ant_library::serve::serve(listener, app)
        .await
        .expect("server failed");
}
