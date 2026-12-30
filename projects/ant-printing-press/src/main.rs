use std::{path::PathBuf, sync::Arc};

use ant_library::get_mode;
use ant_printing_press::roll::{ReceiptFile, Roll, UsbPrinter};
use tracing::debug;

#[tokio::main]
async fn main() {
    ant_library::set_global_logs("ant-printing-press");

    debug!("Setting up state...");
    // Only antworker005 has a printer; dev.sh names a file for receipts elsewhere.
    let roll: Arc<dyn Roll> = match dotenv::var("ANT_PRINTING_PRESS_RECEIPTS") {
        Ok(path) => Arc::new(ReceiptFile::new(PathBuf::from(path))),
        Err(_) => Arc::new(UsbPrinter),
    };
    let state = ant_printing_press::state::AntPrintingPressState { roll };

    let app = ant_printing_press::make_routes(&state).expect("api init");

    let telemetry = ant_library::metrics::Telemetry::new("ant-printing-press");
    let app = telemetry.instrument(app);
    telemetry.serve().await.expect("failed to serve metrics");

    let port = dotenv::var("PRIMARY_PORT")
        .expect("No PRIMARY_PORT variable!")
        .parse::<u16>()
        .expect("PRIMARY_PORT was not u16!");

    debug!("Starting [{}] server on port [{}]...", get_mode(), port);
    let listener = ant_library::serve::listener(port)
        .await
        .unwrap_or_else(|e| panic!("failed to listen on {port}: {e:#}"));
    ant_library::serve::serve(listener, app)
        .await
        .expect("server failed");
}
