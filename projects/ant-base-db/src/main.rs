use std::{path::PathBuf, sync::Arc};

use ant_base_db::{
    admin, copies, identity, make_routes,
    metrics::Metrics,
    query::QueryRole,
    state::{Database, Hand},
};
use ant_library::tls::Files;

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("No {name} variable."))
}

#[tokio::main]
async fn main() {
    // `ant-db-hand health`, the container's health check, asks the hand already serving.
    if std::env::args().nth(1).as_deref() == Some("health") {
        let port = var("HAND_PORT").parse().expect("HAND_PORT was not u16");
        if let Err(e) = ant_base_db::health::check(port, Files::from_env()).await {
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
            name: ant_library::db::DATABASE.to_string(),
            user: ant_library::db::OWNER.to_string(),
        }),
        // The image's own, on its PATH.
        pg_dump: PathBuf::from("pg_dump"),
        metrics,
        // ant-data-silo's hand answers /query as this role, see its Compose service.
        query: std::env::var("QUERY_ROLE")
            .ok()
            .map(|role| Arc::new(QueryRole::new(&role))),
    };

    tokio::spawn(admin::admit_zookeeper_once_up((*hand.database).clone()));
    tokio::spawn(copies::report_forever(
        (*hand.database).clone(),
        hand.metrics.clone(),
    ));

    // A database with an identity, its directory mounted as TYPESOFANTS_TLS_DIR, serves TLS from
    // the copies the hand keeps in ANT_DB_TLS_COPIES, its Compose project's volume in memory.
    match Files::from_env() {
        Some(source) => {
            let passwd = std::fs::read_to_string("/etc/passwd").expect("reading /etc/passwd");
            let owner = identity::owner_of(&passwd, "postgres").expect("no postgres user");
            let copies =
                identity::Copies::new(source, var("ANT_DB_TLS_COPIES").into(), Some(owner));
            tokio::spawn(identity::keep_forever(copies, (*hand.database).clone()));
        }
        None => tracing::info!("No identity: the database and its hand serve without TLS"),
    }

    let app = telemetry.instrument(make_routes(hand));
    telemetry.serve().await.expect("failed to serve metrics");

    let port: u16 = var("HAND_PORT").parse().expect("HAND_PORT was not u16");
    let listener = ant_library::serve::listener(port)
        .await
        .unwrap_or_else(|e| panic!("failed to listen on {port}: {e:#}"));
    ant_base_db::serve(listener, app, Files::from_env())
        .await
        .expect("server failed");
}
