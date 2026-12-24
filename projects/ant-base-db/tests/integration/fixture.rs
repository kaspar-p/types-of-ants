use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};

use ant_base_db::{
    make_routes,
    metrics::{DumpLabels, Metrics},
    query::QueryRole,
    state::{Database, Hand},
};
use ant_library::metrics::Registry;
use ant_library::secret::format::{Format, UserHashes};
use ant_library_test::{axum_test_client::TestClient, db::TestDatabase};
use tempfile::TempDir;

pub const BACKUP_TOKEN: &str = "backing-it-up-token";
pub const OTHER_TOKEN: &str = "on-the-web-token";
pub const AH_TOKEN: &str = "ah-token";

/// The role /query reads as, like ant-data-silo's.
pub const QUERY_ROLE: &str = "silo_query";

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

pub fn clients() -> UserHashes {
    UserHashes::parse(
        format!(
            "ant-backing-it-up:{}\nant-on-the-web:{}\nah:{}\n",
            ant_library::crypto::make_token_hash(BACKUP_TOKEN),
            ant_library::crypto::make_token_hash(OTHER_TOKEN),
            ant_library::crypto::make_token_hash(AH_TOKEN),
        )
        .as_bytes(),
    )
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
        Self::build(pg_dump, None).await
    }

    /// A hand that answers /query as QUERY_ROLE, which may read the table `ant`.
    pub async fn with_query() -> Self {
        let fixture = Self::build(PgDump::Real, Some(QUERY_ROLE)).await;
        fixture
            .connect("typesofants")
            .await
            .batch_execute(&format!(
                "CREATE ROLE {QUERY_ROLE} LOGIN;
                 CREATE TABLE ant (ant_id int PRIMARY KEY, suggestion text);
                 INSERT INTO ant VALUES (1, 'ants that query'), (2, NULL);
                 GRANT SELECT ON ant TO {QUERY_ROLE};
                 REVOKE CREATE ON SCHEMA public FROM PUBLIC;
                 REVOKE TEMPORARY ON DATABASE typesofants FROM PUBLIC;"
            ))
            .await
            .unwrap();
        fixture
    }

    async fn build(pg_dump: PgDump, query_role: Option<&str>) -> Self {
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
            query: query_role.map(|role| Arc::new(QueryRole::new(role))),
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
