use std::format;

use ant_archive_client::{AntArchiveClient, AntArchiveClientError};
use ant_library::routes::Routes;
use axum::{extract::State, routing::post, Json, Router};
use chrono::{DateTime, Datelike, Timelike, Utc};
use http::{header, Method, StatusCode};
use serde::{Deserialize, Serialize};
use tower::ServiceBuilder;
use tower_http::{catch_panic::CatchPanicLayer, cors::CorsLayer};
use tracing::{debug, error, info, warn};

use crate::{metrics::Metrics, rotation::RotationError, state::AntBackingItUpState};

pub mod backup_file;
pub mod crypto;
pub mod hand;
pub mod metrics;
mod rotation;
pub use rotation::backup_key_prefix;
mod slots;
pub mod state;
pub mod storage_client;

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

/// The databases backed up, hourly. Only these are recorded in metrics: a request names its own.
pub const SOURCE_PROJECTS: [&str; 1] = ["ant-data-farm"];

async fn post_backup(
    State(state): State<AntBackingItUpState>,
    Json(req): Json<BackupRequest>,
) -> Result<StatusCode, StatusCode> {
    let started = std::time::Instant::now();
    let result = run_backup(&state, &req).await;
    if SOURCE_PROJECTS.contains(&req.source_project.as_str()) {
        crate::metrics::record_backup(
            &state.metrics,
            &req.source_project,
            result.is_ok(),
            started.elapsed(),
        );
    }
    result
}

/// Dumps the project's database and saves it to ant-archive, then rotates its older backups.
async fn run_backup(
    AntBackingItUpState {
        sd,
        root_dir,
        ant_archive,
        metrics,
        http,
        hand_token,
        ..
    }: &AntBackingItUpState,
    req: &BackupRequest,
) -> Result<StatusCode, StatusCode> {
    if !SOURCE_PROJECTS.contains(&req.source_project.as_str()) {
        warn!("ANT-ERR-007: Unsupported project {}", req.source_project);
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }

    let now = chrono::Utc::now();
    let local_sql_filename = format!(
        "{}.{}-{}-{}.{}-{}-{}.bak.sql",
        req.source_project,
        now.year(),
        now.month(),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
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
    crate::metrics::record_backup_size(metrics, &req.source_project, compressed_size);

    // The newest stays, in case ant-archive has none of it: one, however many uploads fail.
    if let Err(e) = backup_file::keep_only(root_dir, &req.source_project, &local_path) {
        warn!(
            "ANT-ERR-194: removing older local backups of {}: {}",
            req.source_project,
            ant_library::errors::chain(&e)
        );
    }

    {
        // Streamed from the file: read whole, a gigabyte dump pushed its 2GB host into swap.
        info!(
            "Saving {} backup to ant-archive: {}",
            humansize::format_size(compressed_size, humansize::DECIMAL),
            local_path.display()
        );

        let key = format!(
            "{}pgdumpbackup.{}-{}-{}.{}-{}-{}{}",
            backup_key_prefix(&req.source_project),
            now.year(),
            now.month(),
            now.day(),
            now.hour(),
            now.minute(),
            now.second(),
            backup_file::EXTENSION
        );

        rotation::save_backup(
            ant_archive,
            metrics,
            BACKUP_BUCKET,
            &req.source_project,
            &key,
            &local_path,
        )
        .await
        .map_err(|e| {
            error!(
                "ANT-ERR-163: saving backup to ant-archive: {}",
                ant_library::errors::chain(&e)
            );
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    }

    rotation::rotate_backups(ant_archive, BACKUP_BUCKET, &req.source_project)
        .await
        .map_err(|e| {
            error!(
                "ANT-ERR-138: backup saved, but rotation failed: {}",
                ant_library::errors::chain(&e)
            );
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    info!("Backup job successful.");

    Ok(StatusCode::OK)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanBackupsRequest {
    /// The project, e.g. 'ant-data-farm'. This translates to sets of environment variables.
    pub source_project: String,
}

async fn clean_backups(
    State(AntBackingItUpState { ant_archive, .. }): State<AntBackingItUpState>,
    Json(req): Json<CleanBackupsRequest>,
) -> Result<StatusCode, StatusCode> {
    rotation::rotate_backups(&ant_archive, BACKUP_BUCKET, &req.source_project)
        .await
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

/// Records the newest stored backup of each project, so its timestamp is there from startup.
pub async fn record_latest_backups(
    ant_archive: &AntArchiveClient,
    metrics: &Metrics,
) -> Result<(), AntArchiveClientError> {
    rotation::record_latest_backups(ant_archive, metrics, BACKUP_BUCKET).await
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
