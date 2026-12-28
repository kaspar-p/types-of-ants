use std::{fs::exists, path::PathBuf};

use postgresql_embedded::{PostgreSQL, VersionReq};

use ant_library::identity;
use ant_library_db::DatabaseConfig;

/// The Postgres every database runs in production, the one ant-base-db:18.7 installs,
/// see projects/ant-base-db/Dockerfile. Unpinned, tests run on the newest release, and a query newer than production's version
/// passes them and breaks in production.
const POSTGRES_VERSION: &str = "=18.7.0";

/// The server settings every database runs with, from ant-base-db's CMD, with its pg_hba.conf.
const SERVER_SETTINGS: [(&str, &str); 3] = [
    ("wal_level", "logical"),
    ("max_slot_wal_keep_size", "2GB"),
    ("track_commit_timestamp", "on"),
];

pub struct TestDatabase {
    db: PostgreSQL,
    pub config: DatabaseConfig,
    /// Its own copy of ant-base-db's pg_hba.conf, which a test may change: the image's is what
    /// every database deploys with.
    _hba: tempfile::TempPath,
    /// Where it listens on a unix socket, `config.host`: pg_hba.conf lets the socket in as anyone,
    /// as the hand and ant-notary come in, and asks every TCP connection for a certificate.
    _socket: tempfile::TempDir,
}

impl TestDatabase {
    pub async fn new(project: &str) -> Self {
        TestDatabase::with_settings(
            project,
            postgresql_embedded::Settings {
                ..Default::default()
            },
        )
        .await
    }

    pub async fn with_settings(project: &str, mut settings: postgresql_embedded::Settings) -> Self {
        let root = PathBuf::from(env!("CARGO_WORKSPACE_DIR"));

        let pg_tmp_dir = root.join("build").join("pgtmp");
        std::fs::create_dir_all(&pg_tmp_dir).unwrap();

        settings.version = VersionReq::parse(POSTGRES_VERSION).unwrap();
        for (name, value) in SERVER_SETTINGS {
            settings
                .configuration
                .entry(name.to_string())
                .or_insert_with(|| value.to_string());
        }
        let hba = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        std::fs::copy(root.join("projects/ant-base-db/pg_hba.conf"), &hba).unwrap();
        settings
            .configuration
            .insert("hba_file".to_string(), hba.display().to_string());
        let socket = tempfile::TempDir::new().unwrap();
        settings.socket_dir = Some(socket.path().to_path_buf());
        settings.temporary = true;
        settings.installation_dir = pg_tmp_dir;
        let mut pg = PostgreSQL::new(settings);

        pg.setup().await.unwrap();
        pg.start().await.unwrap();

        pg.create_database("typesofants").await.unwrap();

        let mut migration_dirs = vec![
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join(project)
                .join("migrations"),
        ];
        let seed_data_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(project)
            .join("seed-data");
        if exists(&seed_data_path).unwrap() {
            migration_dirs.push(seed_data_path);
        }

        let config = DatabaseConfig {
            port: pg.settings().port,
            host: socket.path().display().to_string(),
            database_name: "typesofants".to_string(),
            database_password: pg.settings().password.clone(),
            database_user: pg.settings().username.clone(),
            migration_dirs,
        };

        Self {
            db: pg,
            config,
            _hba: hba,
            _socket: socket,
        }
    }

    /// A database serving TLS with the identity in `dir`, its files as spiffe-helper writes them,
    /// as a fleet's database does: a TCP client logs in as the role its certificate names. TLS
    /// starts by a reload, as the hand's renewals do.
    pub async fn serving_tls(project: &str, dir: &std::path::Path) -> Self {
        let db = TestDatabase::new(project).await;
        let (client, connection) = tokio_postgres::Config::new()
            .host(&db.config.host)
            .port(db.config.port)
            .user(&db.config.database_user)
            .dbname(&db.config.database_name)
            .connect(tokio_postgres::NoTls)
            .await
            .unwrap();
        tokio::spawn(connection);
        for (name, file) in [
            ("ssl_cert_file", identity::CERTIFICATE_FILE),
            ("ssl_key_file", identity::KEY_FILE),
            ("ssl_ca_file", identity::ROOTS_FILE),
        ] {
            let path = dir.join(file).display().to_string().replace('\'', "''");
            client
                .batch_execute(&format!("alter system set {name} = '{path}'"))
                .await
                .unwrap();
        }
        client
            .batch_execute("alter system set ssl = on")
            .await
            .unwrap();
        client
            .batch_execute("select pg_reload_conf()")
            .await
            .unwrap();
        while client
            .query_one("show ssl", &[])
            .await
            .unwrap()
            .get::<_, String>(0)
            != "on"
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        db
    }

    /// A role `name` may log in as with a certificate naming it, reading and writing every table
    /// as a database's caller does (ant-zookeeper's event_loop/roles.rs).
    pub async fn admit(&self, name: &str) {
        let (client, connection) = tokio_postgres::Config::new()
            .host(&self.config.host)
            .port(self.config.port)
            .user(&self.config.database_user)
            .dbname(&self.config.database_name)
            .connect(tokio_postgres::NoTls)
            .await
            .unwrap();
        tokio::spawn(connection);
        let role = format!("\"{}\"", name.replace('"', "\"\""));
        client
            .batch_execute(&format!(
                "create role {role} login; grant pg_read_all_data, pg_write_all_data to {role};"
            ))
            .await
            .unwrap();
    }

    /// The directory with this Postgres's own binaries, like pg_dump and psql.
    pub fn binary_dir(&self) -> PathBuf {
        self.db.settings().binary_dir()
    }

    /// Puts this Postgres's binaries first on the process's PATH: shell migrations run psql, as
    /// ant-zookeeper's host and each database's dev.sh have it on theirs.
    pub fn put_binaries_on_path(&self) {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![self.binary_dir()];
        paths.extend(std::env::split_paths(&path));
        let path = std::env::join_paths(paths).expect("a PATH");
        // SAFETY: not sound if another thread reads the environment meanwhile, which a test's
        // threads can; the callers' tests did this as edition 2021, where set_var isn't unsafe,
        // and every database's binaries are the same Postgres, so either PATH finds a psql.
        unsafe { std::env::set_var("PATH", path) };
    }
}
