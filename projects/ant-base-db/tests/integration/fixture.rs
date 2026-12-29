use std::{
    net::SocketAddr,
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
use ant_library::{
    http::reqwest,
    metrics::Registry,
    tls::{self, Files},
};
use ant_library_test::{db::TestDatabase, tls_fixture::Ca};
use tempfile::TempDir;

/// The database the hand serves as.
pub const DATABASE: &str = "service.ant-data-farm.prod";
/// What takes dumps.
pub const BACKUP: &str = "service.ant-backing-it-up.prod";
/// A person, who queries.
pub const PERSON: &str = "user.kaspar";
/// A service the hand admits no request of.
pub const OTHER: &str = "service.ant-on-the-web.prod";

/// The role /query reads as, like ant-data-silo's.
pub const QUERY_ROLE: &str = "silo_query";

/// A hand serving on `address`, as DATABASE's identity from `ca`, or without one, as in `ah dev`.
pub struct TestFixture {
    ca: Ca,
    identity: Option<TempDir>,
    address: SocketAddr,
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

pub fn database(db: &TestDatabase) -> Database {
    Database {
        host: db.config.host.clone(),
        port: db.config.port,
        name: db.config.database_name.clone(),
        user: db.config.database_user.clone(),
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
        Self::build(pg_dump, None, true).await
    }

    /// A hand without an identity, as in `ah dev`.
    pub async fn without_identity() -> Self {
        Self::build(PgDump::Real, None, false).await
    }

    /// A hand that answers /query as QUERY_ROLE, which may read the table `ant`.
    pub async fn with_query() -> Self {
        let fixture = Self::build(PgDump::Real, Some(QUERY_ROLE), true).await;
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

    async fn build(pg_dump: PgDump, query_role: Option<&str>, identity: bool) -> Self {
        let db = TestDatabase::new("ant-base-db").await;
        let scripts = TempDir::new().unwrap();
        let pg_dump = match pg_dump {
            PgDump::Real => db.binary_dir().join("pg_dump"),
            PgDump::Script(body) => script(scripts.path(), body),
        };

        let metrics = Metrics::register(&mut Registry::default());
        let hand = Hand {
            database: Arc::new(database(&db)),
            pg_dump,
            metrics: metrics.clone(),
            query: query_role.map(|role| Arc::new(QueryRole::new(role))),
        };

        let ca = Ca::new("test root");
        let identity = identity.then(|| ca.issue(DATABASE));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(ant_base_db::serve(
            listener,
            make_routes(hand),
            identity.as_ref().map(|dir| Files::new(dir.path())),
        ));

        Self {
            ca,
            identity,
            address,
            db,
            metrics,
            _scripts: scripts,
        }
    }

    /// The hand's port.
    pub fn port(&self) -> u16 {
        self.address.port()
    }

    /// The hand's identity's files, None without one.
    pub fn identity(&self) -> Option<Files> {
        self.identity.as_ref().map(|dir| Files::new(dir.path()))
    }

    /// A request to `path` as `caller`, an identity from the hand's roots, over mutual TLS; over
    /// plain HTTP, as anyone, to a hand without an identity.
    pub fn request(&self, method: reqwest::Method, caller: &str, path: &str) -> reqwest::RequestBuilder {
        if self.identity.is_none() {
            return reqwest::Client::new()
                .request(method, format!("http://{}{path}", self.address));
        }
        let files = self.ca.issue(caller);
        // The client reads the files as it's built.
        tls::client(&Files::new(files.path()), "127.0.0.1")
            .unwrap()
            .request(method, format!("https://{DATABASE}:{}{path}", self.address.port()))
    }

    pub fn get(&self, caller: &str, path: &str) -> reqwest::RequestBuilder {
        self.request(reqwest::Method::GET, caller, path)
    }

    pub fn post(&self, caller: &str, path: &str) -> reqwest::RequestBuilder {
        self.request(reqwest::Method::POST, caller, path)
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
        .dbname(database)
        .connect(tokio_postgres::NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);
    client
}
