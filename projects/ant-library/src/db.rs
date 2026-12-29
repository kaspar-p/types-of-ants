use std::{fs::read_to_string, ops::Deref, path::PathBuf, sync::Arc};

use async_trait::async_trait;
use bb8::{Pool, PooledConnection};
use prometheus_client::metrics::histogram::Histogram;
use std::fs::read_dir;
use tracing::debug;

use crate::sd::pg::{Login, PostgresManager};
use crate::sd::reader::ServiceDiscovery;

pub use ant_library_db::DatabaseConfig;

/// Every typesofants database's name, in every environment: the one Postgres's first start makes,
/// as each database's docker-compose.yml has it, which its migrations are applied to.
pub const DATABASE: &str = "typesofants";

/// Every typesofants database's owner, the superuser Postgres's first start makes, as its image
/// names it by default. ant-base-db's entrypoint renames an older database's to it.
pub const OWNER: &str = "postgres";

/// A bb8 connection pool backed by `PostgresManager`. For static connections the
/// manager holds a fixed endpoint; for SD-based connections it re-resolves on every checkout
/// and recycles connections when the endpoint changes. bb8 doesn't hand back its manager, so the
/// pool keeps the manager's timings for its metrics.
#[derive(Clone)]
pub struct ConnectionPool {
    pool: Pool<PostgresManager>,
    held_seconds: Histogram,
}

impl ConnectionPool {
    /// See `PostgresManager::held_seconds`.
    pub fn held_seconds(&self) -> &Histogram {
        &self.held_seconds
    }
}

impl Deref for ConnectionPool {
    type Target = Pool<PostgresManager>;
    fn deref(&self) -> &Self::Target {
        &self.pool
    }
}

/// Connections a pool keeps open while idle. bb8 closes an idle connection after 10 minutes, and
/// opening one on a request's path is a connect and a login on a slow CPU; replacing them happens
/// in the background instead.
pub const MIN_IDLE_CONNECTIONS: u32 = 2;

/// A pool to a database at an address known in advance: ant-library-test's embedded databases,
/// which aren't in Consul. Services find theirs with [`database_connection_discovered`].
pub async fn database_connection(config: &DatabaseConfig) -> Result<ConnectionPool, anyhow::Error> {
    debug!(
        "Connecting to database postgresql://{}:{}/{}",
        config.host, config.port, config.database_name
    );

    let manager = || {
        PostgresManager::new_static(
            &config.host,
            config.port,
            &config.database_name,
            &config.database_user,
            &config.database_password,
        )
    };
    migrated_pool(manager, &config.migration_dirs).await
}

/// `project`'s database, found in Consul on every new connection, which is recycled when the
/// endpoint changes. A service with an identity logs in with it, as the role its certificate
/// names; one without, in dev, as the owner, whom dev's databases let in without a password.
pub async fn database_connection_discovered(
    sd: Arc<ServiceDiscovery>,
    project: &str,
    migration_dirs: Vec<PathBuf>,
) -> Result<ConnectionPool, anyhow::Error> {
    debug!("Connecting to database '{project}' via service discovery");
    let login = match crate::tls::Files::from_env() {
        Some(files) => Login::Identity(Box::new(files)),
        None => Login::Owner,
    };
    let manager =
        || PostgresManager::new_dynamic(sd.clone(), project, DATABASE, login.clone());
    migrated_pool(manager, &migration_dirs).await
}

/// Migrates on a connection of its own before the pool opens its idle ones: a migration that
/// sets the database's search_path reaches only sessions opened after it.
async fn migrated_pool(
    manager: impl Fn() -> PostgresManager,
    migration_dirs: &[PathBuf],
) -> Result<ConnectionPool, anyhow::Error> {
    if !migration_dirs.is_empty() {
        let migrating = Pool::builder().max_size(1).build(manager()).await?;
        for migration_dir in migration_dirs {
            apply_migrations(migrating.get().await?, migration_dir).await?;
        }
    }

    let manager = manager();
    let held_seconds = manager.held_seconds();
    Ok(ConnectionPool {
        pool: Pool::builder()
            .min_idle(Some(MIN_IDLE_CONNECTIONS))
            .build(manager)
            .await?,
        held_seconds,
    })
}

/// A client connected like [`database_connection`], to a test's database.
#[async_trait]
pub trait TypesOfAntsDatabase: Sized {
    async fn connect(config: &DatabaseConfig) -> Result<Self, anyhow::Error>;
}

/// Bootstrap the database with many migration files, ordered by their filenames within a directory.
pub async fn apply_migrations<'a>(
    db_con: PooledConnection<'a, PostgresManager>,
    migration_dir: &PathBuf,
) -> Result<(), anyhow::Error> {
    let mut files: Vec<std::fs::DirEntry> = read_dir(migration_dir)
        .expect("reading migration dir failed")
        .map(|r| r.expect("path invalid"))
        .filter(|f| f.file_type().unwrap().is_file())
        .collect();
    files.sort_by_key(|dir| dir.path());

    for file in files {
        debug!("Bootstrapping with: {}", file.path().display());

        match file
            .path()
            .extension()
            .expect("file had no extension")
            .to_str()
            .unwrap()
        {
            "sql" => {
                let ddl = read_to_string(file.path()).expect("failed to read SQL file.");
                db_con
                    .batch_execute(&ddl)
                    .await
                    .expect("Failed to execute SQL file.");
            }
            "sh" => {
                std::process::Command::new(file.path())
                    .output()
                    .expect("Failed to execute bootstrap shell file.");
            }
            _ => continue,
        }
    }

    Ok(())
}
