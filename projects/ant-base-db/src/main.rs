use std::{path::PathBuf, sync::Arc};

use ant_base_db::{
    auth::Clients,
    make_routes,
    metrics::Metrics,
    query::QueryRole,
    state::{Database, Hand},
};

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("No {name} variable."))
}

/// A secret the container's Compose file mounts, named by a variable like the Postgres image's
/// own POSTGRES_PASSWORD_FILE.
fn secret(file_var: &str) -> String {
    let path = var(file_var);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("reading {file_var} {path}: {e}"))
        .trim()
        .to_string()
}

#[tokio::main]
async fn main() {
    // `ant-db-hand health`, the container's health check, asks the hand already serving.
    if std::env::args().nth(1).as_deref() == Some("health") {
        let port = var("HAND_PORT");
        if let Err(e) = ant_base_db::health::check(&format!("http://127.0.0.1:{port}")).await {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
        return;
    }

    // A database's hand is named after it, like ant-data-farm-hand.
    ant_library::set_global_logs("ant-db-hand");

    // Its metrics are its database's: Prometheus scrapes the database's metrics port, served here.
    let mut telemetry = ant_library::metrics::Telemetry::new("ant-db-hand");
    let metrics = telemetry.register(Metrics::register);

    let hand = Hand {
        database: Arc::new(Database {
            host: var("DATABASE_HOST"),
            port: var("DATABASE_PORT")
                .parse()
                .expect("DATABASE_PORT was not u16"),
            name: secret("POSTGRES_DB_FILE"),
            user: secret("POSTGRES_USER_FILE"),
            password: secret("POSTGRES_PASSWORD_FILE"),
        }),
        clients: Arc::new(
            Clients::parse(&secret("HAND_CLIENTS_FILE")).expect("malformed HAND_CLIENTS_FILE"),
        ),
        // The image's own, on its PATH.
        pg_dump: PathBuf::from("pg_dump"),
        metrics,
        // ant-data-silo's hand answers /query as this role, see its Compose service.
        query: std::env::var("QUERY_ROLE")
            .ok()
            .map(|role| Arc::new(QueryRole::new(&role))),
    };

    let app = telemetry.instrument(make_routes(hand));
    telemetry.serve().await.expect("failed to serve metrics");

    let port: u16 = var("HAND_PORT").parse().expect("HAND_PORT was not u16");
    let listener = ant_library::serve::listener(port)
        .await
        .unwrap_or_else(|e| panic!("failed to listen on {port}: {e:#}"));
    ant_library::serve::serve(listener, app)
        .await
        .expect("server failed");
}
