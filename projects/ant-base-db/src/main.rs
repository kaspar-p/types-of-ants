use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use ant_base_db::{
    copies, identity, make_routes,
    metrics::Metrics,
    query::QueryRole,
    state::{Database, Hand},
};
use ant_library::{
    secret::{
        format::{Text, UserHashes},
        load_secret_file, Secret,
    },
    tls::Files,
};

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("No {name} variable."))
}

/// A secret the container's Compose file mounts, named by a variable like the Postgres image's
/// own POSTGRES_PASSWORD_FILE.
fn secret(file_var: &str) -> Secret {
    let path = var(file_var);
    load_secret_file(Path::new(&path)).unwrap_or_else(|e| panic!("reading {file_var} {path}: {e}"))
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
            name: secret("POSTGRES_DB_FILE")
                .parse::<Text>()
                .expect("POSTGRES_DB_FILE")
                .0,
            user: secret("POSTGRES_USER_FILE")
                .parse::<Text>()
                .expect("POSTGRES_USER_FILE")
                .0,
            password: secret("POSTGRES_PASSWORD_FILE")
                .parse::<Text>()
                .expect("POSTGRES_PASSWORD_FILE")
                .0,
        }),
        clients: Arc::new(
            secret("HAND_CLIENTS_FILE")
                .parse::<UserHashes>()
                .expect("malformed HAND_CLIENTS_FILE"),
        ),
        // The image's own, on its PATH.
        pg_dump: PathBuf::from("pg_dump"),
        metrics,
        // ant-data-silo's hand answers /query as this role, see its Compose service.
        query: std::env::var("QUERY_ROLE")
            .ok()
            .map(|role| Arc::new(QueryRole::new(&role))),
    };

    tokio::spawn(copies::report_forever(
        (*hand.database).clone(),
        hand.metrics.clone(),
    ));

    // A database with an identity, its directory mounted as TYPESOFANTS_TLS_DIR, serves TLS from
    // the copies the hand keeps in ANT_DB_TLS_COPIES, its Compose project's volume in memory.
    match Files::from_env() {
        Some(source) if source.written() => {
            let passwd = std::fs::read_to_string("/etc/passwd").expect("reading /etc/passwd");
            let owner = identity::owner_of(&passwd, "postgres").expect("no postgres user");
            let copies =
                identity::Copies::new(source, var("ANT_DB_TLS_COPIES").into(), Some(owner));
            tokio::spawn(identity::keep_forever(copies, (*hand.database).clone()));
        }
        _ => tracing::info!("No identity: the database serves without TLS"),
    }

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
