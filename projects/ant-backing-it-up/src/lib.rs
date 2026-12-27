use std::format;

use ant_library::routes::Routes;
use axum::{extract::State, routing::post, Json, Router};
use chrono::{DateTime, Utc};
use http::{header, Method, StatusCode};
use serde::{Deserialize, Serialize};
use tower::ServiceBuilder;
use tower_http::{catch_panic::CatchPanicLayer, cors::CorsLayer};
use tracing::{debug, error, info, warn};

use crate::{metrics::Metrics, rotation::RotationError, state::AntBackingItUpState};

pub mod backup_file;
pub mod hand;
pub mod metrics;
mod rotation;
pub use rotation::{backup_key_prefix, ArchiveBucket, BackupStore};
mod slots;
pub use slots::SlotEntry;
pub mod state;
pub mod storage_nodes;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupRequest {
    /// The project, e.g. 'ant-data-farm'. This translates to sets of environment variables.
    pub source_project: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupResponse {
    occurred_at: DateTime<Utc>,
}

/// The ant-archive bucket backups are stored in.
pub const BACKUP_BUCKET: &str = "b-typesofants";

/// Where a project's backups are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    AntArchive,
    /// The storage nodes' `.sys-bootstrap` namespace, see `storage_nodes`.
    StorageNodes,
}

impl Destination {
    /// ant-archive-db's backups are on the storage nodes: ant-archive reads every object through
    /// ant-archive-db, so it can't hold the backup that restores it.
    pub fn of(source_project: &str) -> Self {
        match source_project {
            "ant-archive-db" => Destination::StorageNodes,
            _ => Destination::AntArchive,
        }
    }

    /// The biggest backup it takes.
    pub fn size_limit(&self) -> u64 {
        match self {
            Destination::AntArchive => ant_archive_client::MAX_OBJECT_BYTES,
            Destination::StorageNodes => ant_archive_storage_client::MAX_BLOB_BYTES,
        }
    }
}

impl std::fmt::Display for Destination {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Destination::AntArchive => "ant-archive",
            Destination::StorageNodes => "the storage nodes",
        })
    }
}

/// Every database in Consul, in this environment: what's backed up, hourly, and rotated.
async fn databases(
    sd: &ant_library::sd::reader::ServiceDiscovery,
) -> Result<Vec<String>, StatusCode> {
    sd.databases().await.map_err(|e| {
        error!("ANT-ERR-213: listing the databases in Consul: {e:#}");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

async fn post_backup(
    State(state): State<AntBackingItUpState>,
    Json(req): Json<BackupRequest>,
) -> Result<StatusCode, StatusCode> {
    let started = std::time::Instant::now();
    let databases = databases(&state.sd).await?;
    let result = run_backup(&state, &req, &databases).await;
    // Only a database's backups are recorded in metrics: a request names its own.
    if databases.contains(&req.source_project) {
        crate::metrics::record_backup(
            &state.metrics,
            &req.source_project,
            result.is_ok(),
            started.elapsed(),
        );
    }
    result
}

/// Dumps the project's database and saves it to its destination, then rotates its older backups.
async fn run_backup(
    AntBackingItUpState {
        sd,
        root_dir,
        ant_archive,
        storage_nodes,
        metrics,
        http,
        hand_token,
    }: &AntBackingItUpState,
    req: &BackupRequest,
    databases: &[String],
) -> Result<StatusCode, StatusCode> {
    if !databases.contains(&req.source_project) {
        warn!("ANT-ERR-007: Unsupported project {}", req.source_project);
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }

    let now = chrono::Utc::now();
    let local_sql_filename = format!(
        "{}.{}.bak.sql",
        req.source_project,
        backup_file::time_name(now)
    );
    let local_sql_path = root_dir.join(&local_sql_filename);

    // The database's hand dumps it, with the server's own pg_dump.
    info!("Dumping {} through its hand", req.source_project);
    let size = hand::dump(sd, http, hand_token, &req.source_project, &local_sql_path)
        .await
        .map_err(|e| {
            error!(
                "ANT-ERR-011: dumping {}: {}",
                req.source_project,
                ant_library::errors::chain(&e)
            );
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    // Compressed a piece at a time, like the dump is written: plain SQL outgrew what ant-archive
    // takes, and compresses to a fraction of it.
    let (local_path, compressed_size) = {
        let sql = local_sql_path.clone();
        tokio::task::spawn_blocking(move || backup_file::compress(&sql))
            .await
            .expect("compression panicked")
            .map_err(|e| {
                error!(
                    "ANT-ERR-193: compressing {}: {}",
                    local_sql_path.display(),
                    ant_library::errors::chain(&e)
                );
                StatusCode::INTERNAL_SERVER_ERROR
            })?
    };
    info!(
        "Compressed {} of SQL to {}",
        humansize::format_size(size, humansize::DECIMAL),
        humansize::format_size(compressed_size, humansize::DECIMAL)
    );
    let destination = Destination::of(&req.source_project);
    crate::metrics::record_backup_size(
        metrics,
        &req.source_project,
        compressed_size,
        destination.size_limit(),
    );

    // The newest stays, in case its store has none of it: one, however many uploads fail.
    if let Err(e) = backup_file::keep_only(root_dir, &req.source_project, &local_path) {
        warn!(
            "ANT-ERR-194: removing older local backups of {}: {}",
            req.source_project,
            ant_library::errors::chain(&e)
        );
    }

    {
        info!(
            "Saving {} backup to {destination}: {}",
            humansize::format_size(compressed_size, humansize::DECIMAL),
            local_path.display()
        );

        let key = format!(
            "{}pgdumpbackup.{}{}",
            backup_key_prefix(&req.source_project),
            backup_file::time_name(now),
            backup_file::EXTENSION
        );

        match destination {
            Destination::AntArchive => {
                save_and_rotate(
                    ant_archive,
                    metrics,
                    &req.source_project,
                    &key,
                    &local_path,
                    databases,
                )
                .await?
            }
            Destination::StorageNodes => {
                save_and_rotate(
                    storage_nodes,
                    metrics,
                    &req.source_project,
                    &key,
                    &local_path,
                    databases,
                )
                .await?
            }
        }
    }

    info!("Backup job successful.");

    Ok(StatusCode::OK)
}

/// Saves the backup at `path` to `store` as `key`, then rotates the project's older backups there.
async fn save_and_rotate<S: BackupStore>(
    store: &S,
    metrics: &Metrics,
    source_project: &str,
    key: &str,
    path: &std::path::Path,
    databases: &[String],
) -> Result<(), StatusCode> {
    rotation::save_backup(store, metrics, source_project, key, path)
        .await
        .map_err(|e| {
            error!(
                "ANT-ERR-163: saving backup of {source_project}: {}",
                ant_library::errors::chain(&e)
            );
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    rotation::rotate_backups(store, source_project, databases)
        .await
        .map_err(|e| {
            error!(
                "ANT-ERR-138: backup saved, but rotation failed: {}",
                ant_library::errors::chain(&e)
            );
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanBackupsRequest {
    /// The project, e.g. 'ant-data-farm'. This translates to sets of environment variables.
    pub source_project: String,
}

async fn clean_backups(
    State(AntBackingItUpState {
        sd,
        ant_archive,
        storage_nodes,
        ..
    }): State<AntBackingItUpState>,
    Json(req): Json<CleanBackupsRequest>,
) -> Result<StatusCode, StatusCode> {
    let databases = databases(&sd).await?;
    match Destination::of(&req.source_project) {
        Destination::AntArchive => {
            rotation::rotate_backups(&ant_archive, &req.source_project, &databases).await
        }
        Destination::StorageNodes => {
            rotation::rotate_backups(&storage_nodes, &req.source_project, &databases).await
        }
    }
    .map_err(|e| match e {
        RotationError::UnsupportedProject(_) => {
            warn!("ANT-ERR-139: {}", ant_library::errors::chain(&e));
            StatusCode::BAD_REQUEST
        }
        e => {
            error!(
                "ANT-ERR-140: rotation failed: {}",
                ant_library::errors::chain(&e)
            );
            StatusCode::INTERNAL_SERVER_ERROR
        }
    })?;

    Ok(StatusCode::OK)
}

/// Records the newest backup of each of `databases` stored in `store`, at `destination`, so its
/// timestamp is there from startup.
pub async fn record_latest_backups<S: BackupStore>(
    store: &S,
    destination: Destination,
    metrics: &Metrics,
    databases: &[String],
) -> Result<(), S::Error> {
    let projects: Vec<&str> = databases
        .iter()
        .map(String::as_str)
        .filter(|p| Destination::of(p) == destination)
        .collect();
    rotation::record_latest_backups(store, metrics, &projects).await
}

pub fn make_routes(s: AntBackingItUpState) -> Result<Router, anyhow::Error> {
    debug!("Initializing API route...");

    let cors = CorsLayer::new()
        .allow_methods([Method::GET, Method::POST, Method::POST])
        .allow_headers([header::CONTENT_TYPE]);

    debug!("Initializing site routes...");
    let app = Routes::new()
        .post("/backup", post(post_backup))
        .post("/clean", post(clean_backups))
        .build()
        .with_state(s)
        .layer(
            ServiceBuilder::new()
                .layer(ant_library::middleware::http_log_layer())
                .layer(cors)
                .layer(CatchPanicLayer::custom(
                    ant_library::middleware::catch_panic,
                ))
                .layer(ServiceBuilder::new().layer(axum::middleware::from_fn(
                    ant_library::middleware::print_request_response,
                ))),
        );

    Ok(app)
}
