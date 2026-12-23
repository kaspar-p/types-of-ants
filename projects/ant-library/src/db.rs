use std::{fs::read_to_string, ops::Deref, path::PathBuf, sync::Arc};

use async_trait::async_trait;
use bb8::{Pool, PooledConnection};
use prometheus_client::metrics::histogram::Histogram;
use std::fs::read_dir;
use tracing::debug;

use crate::sd::pg::PostgresManager;
use crate::sd::reader::ServiceDiscovery;

pub use ant_library_db::DatabaseConfig;

/// Credentials and migration config without a static host/port — used with service discovery.
#[derive(Debug, Clone)]
pub struct DatabaseCredentialsConfig {
    pub database_name: String,
    pub database_user: String,
    pub database_password: String,
    pub migration_dirs: Vec<PathBuf>,
}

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

/// Build a static connection pool from a `DatabaseConfig` (host/port known at startup).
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

/// Build a dynamic connection pool whose host/port are resolved via Consul on every
/// new connection. Connections are automatically recycled when the endpoint changes.
pub async fn database_connection_dynamic(
    sd: Arc<ServiceDiscovery>,
    service: impl Into<String>,
    config: &DatabaseCredentialsConfig,
) -> Result<ConnectionPool, anyhow::Error> {
    let service = service.into();
    debug!("Connecting to database '{}' via service discovery", service);

    let manager = || {
        PostgresManager::new_dynamic(
            sd.clone(),
            service.clone(),
            &config.database_name,
            &config.database_user,
            &config.database_password,
        )
    };
    migrated_pool(manager, &config.migration_dirs).await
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
