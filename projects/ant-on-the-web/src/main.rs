use ant_data_farm::AntDataFarmClient;
use ant_library::{clock::WallClock, rng::SystemRng};
use ant_library::{get_mode, sd::reader::ServiceDiscovery};
use ant_on_the_web::{
    email::MailjetEmailSender,
    github::GitHub,
    metrics::Metrics,
    released_ants::ReleasedAnts,
    sms::Sms,
    state::InnerApiState,
    x_ant::{XAntNames, X_ANT_NAMES},
    ApiOptions,
};
use std::{path::PathBuf, sync::Arc};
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

    let dao = Arc::new(
        AntDataFarmClient::connect_discovered(Arc::new(sd.clone()), vec![])
            .await
            .expect("db connection failed"),
    );
    let x_ant = XAntNames::load(dao.clone(), X_ANT_NAMES)
        .await
        .expect("reading x-ant names failed");

    let mut telemetry = ant_library::metrics::Telemetry::new("ant-on-the-web");
    let metrics = telemetry.register(Metrics::register);

    debug!("Setting up state...");
    let state = InnerApiState {
        // Static files all stored locally in ./static
        static_dir: PathBuf::from("./static"),

        version: ant_library::manifest_file::read_local_manifest_file(None).commit_number,

        sd: Arc::new(sd),
        released: Arc::new(ReleasedAnts::new(dao.clone())),
        dao,
        x_ant: Arc::new(x_ant),

        // Twilio client for sending texts
        sms: Arc::new(Sms::new(
            &dotenv::var("ANT_ON_THE_WEB_TWILIO_URL").expect("No ANT_ON_THE_WEB_TWILIO_URL."),
        )),

        // Mailjet client for sending emails
        email: Arc::new(MailjetEmailSender::new(
            &dotenv::var("ANT_ON_THE_WEB_MAILJET_URL").expect("No ANT_ON_THE_WEB_MAILJET_URL."),
        )),

        // GitHub's GraphQL API, for README cards
        github: Arc::new(GitHub::new()),

        rng: Arc::new(SystemRng),
        clock: Arc::new(WallClock),

        metrics,
    };
    let app =
        ant_on_the_web::make_routes(&state, ApiOptions { tps: 250 }).expect("route init failed");

    telemetry.register_pool(state.dao.pool.clone());
    let app = telemetry.instrument(app);
    telemetry.serve().await.expect("failed to serve metrics");

    let port: u16 = dotenv::var("PRIMARY_PORT")
        .expect("PRIMARY_PORT environment variable not found")
        .parse()
        .expect("PRIMARY_PORT was not u16");

    debug!("Starting [{}] server on port [{}]...", get_mode(), port);
    let listener = ant_library::serve::listener(port)
        .await
        .unwrap_or_else(|e| panic!("failed to listen on {port}: {e:#}"));
    ant_library::serve::serve(listener, app)
        .await
        .expect("server failed");
}
