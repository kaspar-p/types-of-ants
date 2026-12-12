use ant_data_farm::AntDataFarmClient;
use ant_library::{clock::WallClock, rng::SystemRng};
use ant_library::{get_mode, sd::reader::ServiceDiscovery};
use ant_on_the_web::{email::MailjetEmailSender, sms::Sms, state::InnerApiState, ApiOptions};
use std::{net::SocketAddr, path::PathBuf, sync::Arc};
use tracing::debug;

#[tokio::main]
async fn main() {
    ant_library::set_global_logs("ant-on-the-web");

    let sd = ServiceDiscovery::new(
        dotenv::var("ANT_MATCHMAKER_HTTP_PORT")
            .expect("No ANT_MATCHMAKER_HTTP_PORT variable!")
            .parse::<u16>()
            .expect("ANT_MATCHMAKER_HTTP_PORT was not u16!"),
        ant_library::sd::Role::from_env().expect("role from TYPESOFANTS_ENV"),
    );

    let dao = AntDataFarmClient::connect_discovered(Arc::new(sd.clone()), vec![])
        .await
        .expect("db connection failed");

    debug!("Setting up state...");
    let state = InnerApiState {
        // Static files all stored locally in ./static
        static_dir: PathBuf::from("./static"),

        sd: Arc::new(sd),
        dao: Arc::new(dao),

        // Twilio client for sending texts
        sms: Arc::new(Sms::new()),

        // Mailjet client for sending emails
        email: Arc::new(MailjetEmailSender::new()),

        rng: Arc::new(SystemRng),
        clock: Arc::new(WallClock),
    };
    let app =
        ant_on_the_web::make_routes(&state, ApiOptions { tps: 250 }).expect("route init failed");

    let mut telemetry = ant_library::metrics::Telemetry::new("ant-on-the-web");
    telemetry.register_pool(state.dao.pool.clone());
    let app = telemetry.instrument(app);
    telemetry.serve().await.expect("failed to serve metrics");

    let port: u16 = dotenv::var("PRIMARY_PORT")
        .expect("PRIMARY_PORT environment variable not found")
        .parse()
        .expect("PRIMARY_PORT was not u16");

    debug!("Starting [{}] server on port [{}]...", get_mode(), port);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect(format!("failed to bind server to {port}").as_str());
    axum::serve(listener, app).await.expect("server failed");
}
