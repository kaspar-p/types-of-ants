use std::{fs::exists, path::PathBuf};

use postgresql_embedded::{PostgreSQL, VersionReq};

use ant_library_db::DatabaseConfig;

/// The Postgres every database runs in production, the one ant-base-db:18.7 installs,
/// see projects/ant-base-db/Dockerfile. Unpinned, tests run on the newest release, and a query newer than production's version
/// passes them and breaks in production.
const POSTGRES_VERSION: &str = "=18.7.0";

/// The server settings every database runs with, from ant-base-db's CMD.
const SERVER_SETTINGS: [(&str, &str); 3] = [
    ("wal_level", "logical"),
    ("max_slot_wal_keep_size", "2GB"),
    ("track_commit_timestamp", "on"),
];

pub struct TestDatabase {
    db: PostgreSQL,
    pub config: DatabaseConfig,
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
            host: pg.settings().host.clone(),
            database_name: "typesofants".to_string(),
            database_password: pg.settings().password.clone(),
            database_user: pg.settings().username.clone(),
            migration_dirs,
        };

        Self { db: pg, config }
    }

    /// The directory with this Postgres's own binaries, like pg_dump and psql.
    pub fn binary_dir(&self) -> PathBuf {
        self.db.settings().binary_dir()
    }
}
