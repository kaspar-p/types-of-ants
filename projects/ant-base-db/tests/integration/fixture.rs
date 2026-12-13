use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};

use ant_base_db::{
    auth::Clients,
    make_routes,
    metrics::{DumpLabels, Metrics},
    state::{Database, Hand},
};
use ant_library::metrics::Registry;
use ant_library_test::{axum_test_client::TestClient, db::TestDatabase};
use tempfile::TempDir;

pub const BACKUP_TOKEN: &str = "backing-it-up-token";
pub const OTHER_TOKEN: &str = "on-the-web-token";

pub struct TestFixture {
    pub client: TestClient,
    pub db: TestDatabase,
    pub metrics: Metrics,
    _scripts: TempDir,
}

pub enum PgDump {
    /// The test Postgres's own.
    Real,
    /// A script standing in for pg_dump, for failures a real one won't have on cue.
    Script(&'static str),
}

pub fn clients() -> Clients {
    Clients::parse(&format!(
        "ant-backing-it-up:{}\nant-on-the-web:{}\n",
        ant_library::crypto::make_token_hash(BACKUP_TOKEN),
        ant_library::crypto::make_token_hash(OTHER_TOKEN),
    ))
    .unwrap()
}

pub fn database(db: &TestDatabase) -> Database {
    Database {
        host: db.config.host.clone(),
        port: db.config.port,
        name: db.config.database_name.clone(),
        user: db.config.database_user.clone(),
        password: db.config.database_password.clone(),
    }
}

fn script(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("pg_dump");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

impl TestFixture {
    pub async fn new(pg_dump: PgDump) -> Self {
        let db = TestDatabase::new("ant-base-db").await;
        let scripts = TempDir::new().unwrap();
        let pg_dump = match pg_dump {
            PgDump::Real => db.binary_dir().join("pg_dump"),
            PgDump::Script(body) => script(scripts.path(), body),
        };

        let metrics = Metrics::register(&mut Registry::default());
        let hand = Hand {
            database: Arc::new(database(&db)),
            clients: Arc::new(clients()),
            pg_dump,
            metrics: metrics.clone(),
        };

        Self {
            client: TestClient::new(make_routes(hand)).await,
            db,
            metrics,
            _scripts: scripts,
        }
    }

    /// Dumps that ended with `result`, "complete" or "failed".
    pub fn dumps(&self, result: &str) -> u64 {
        self.metrics
            .dumps
            .get_or_create(&DumpLabels {
                result: result.to_string(),
            })
            .get()
    }

    pub async fn connect(&self, database: &str) -> tokio_postgres::Client {
        connect(&self.db, database).await
    }
}

pub async fn connect(db: &TestDatabase, database: &str) -> tokio_postgres::Client {
    let (client, connection) = tokio_postgres::Config::new()
        .host(&db.config.host)
        .port(db.config.port)
        .user(&db.config.database_user)
        .password(&db.config.database_password)
        .dbname(database)
        .connect(tokio_postgres::NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);
    client
}
