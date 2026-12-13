use ant_library::get_mode;
use tracing::debug;

#[tokio::main]
async fn main() {
    ant_library::set_global_logs("ant-printing-press");

    debug!("Setting up state...");
    let state = ant_printing_press::state::AntPrintingPressState {};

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
