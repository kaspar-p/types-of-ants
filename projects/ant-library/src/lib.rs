use ::http::{header, HeaderValue};
use axum::{
    body::Body,
    http::{Request, StatusCode},
    middleware::Next,
    response::IntoResponse,
};
use std::{env::set_var, fmt::Display};
use tracing::{debug, error, Level};
use tracing_subscriber::{fmt::writer::Tee, EnvFilter, FmtSubscriber};

pub mod clock;
pub mod crypto;
pub mod db;
pub mod env;
pub mod errors;
pub mod find_up;
pub mod headers;
pub mod host_architecture;
pub mod http;
pub mod identity;
pub mod manifest_file;
pub mod metrics;
pub mod middleware;
pub mod path_component;
pub mod ring;
pub mod rng;
pub mod routes;
pub mod sd;
pub mod secret;
pub mod serve;
pub mod services;
pub mod tls;

/// The standard ping that all typesofants web servers should use.
pub async fn api_ping() -> (StatusCode, String) {
    (StatusCode::OK, "healthy ant".to_string())
}

/// An API fallback function declaring which routes exist for the user to query.
pub fn api_fallback(routes: &[&str]) -> (StatusCode, String) {
    (
        StatusCode::NOT_FOUND,
        format!(
            "Unknown route. Valid routes are:\n{}",
            routes
                .iter()
                .map(|&r| String::from(r))
                .map(|r| { " -> ".to_owned() + &r + "\n" })
                .collect::<String>()
        ),
    )
}

pub fn set_global_logs(project: &str) {
    set_global_logs_to(project, std::io::stdout);
    // A server's logs start with when it started; a command-line tool's stderr is read beside
    // its output, so it says nothing it wasn't asked.
    debug!("Logs initialized...");
}

/// For command-line tools: their logs go to stderr, so stdout is only their output, which can be
/// piped, like `ah tool ant-monitor read ops > ops.json`.
pub fn set_cli_logs(project: &str) {
    set_global_logs_to(project, std::io::stderr);
}

fn set_global_logs_to<W>(project: &str, console: W)
where
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    // SAFETY: according to this discussion: https://users.rust-lang.org/t/unsafe-std-set-var-change/112704/68
    // this function is unsafe if-and-only-if there is FFI code modifying the environment lock that the
    // rust standard library sets. We don't use FFI!
    unsafe {
        set_var("RUST_LOG", "debug");
    }
    let dotenv = env::load_dotenv();

    // Initialize tracing
    let subscriber = FmtSubscriber::builder()
        .with_max_level(Level::DEBUG)
        .with_file(false)
        .with_line_number(false)
        .with_env_filter(
            EnvFilter::try_from_env("RUST_LOG")
                .unwrap()
                .add_directive(format!("{}=debug", project).parse().unwrap())
                .add_directive("ant_library=debug".parse().unwrap())
                .add_directive("ant_data_farm=debug".parse().unwrap())
                .add_directive("glimmer=debug".parse().unwrap())
                .add_directive("tower_http=debug".parse().unwrap())
                .add_directive("axum::rejection=trace".parse().unwrap())
                .add_directive("tokio_cron_scheduler=debug".parse().unwrap())
                .add_directive("hyper=warn".parse().unwrap())
                .add_directive("h2=warn".parse().unwrap()),
        )
        .with_ansi(false)
        .with_writer(Tee::new(
            console,
            tracing_appender::rolling::hourly("./logs", format!("{}.log", project)),
        ))
        .finish();

    tracing::subscriber::set_global_default(subscriber).unwrap();

    if let Err(e) = dotenv {
        error!(
            "Failed to load .env, some settings may be missing: {}",
            errors::chain(&e)
        );
    }
}

#[derive(Debug)]
pub enum Mode {
    Dev,
    Prod,
}

impl Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self {
            Mode::Dev => f.write_str("DEV")?,
            Mode::Prod => f.write_str("PRODUCTION")?,
        };
        Ok(())
    }
}

pub fn get_mode() -> Mode {
    match dotenv::var("ANT_ON_THE_WEB_MODE") {
        Ok(mode) if mode.as_str() == "dev" => Mode::Dev,
        _ => Mode::Prod,
    }
}

pub async fn middleware_mode_headers(
    req: Request<Body>,
    next: Next,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    let mut response = next.run(req).await;

    let response = match get_mode() {
        Mode::Dev => {
            let headers = response.headers_mut();
            headers.append(
                header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                HeaderValue::from_str("true").unwrap(),
            );
            response
        }
        Mode::Prod => response,
    };
    Ok(response)
}
