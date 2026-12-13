use std::format;

use ant_archive_client::{AntArchiveClient, AntArchiveClientError};
use ant_library::routes::Routes;
use axum::{extract::State, routing::post, Json, Router};
use chrono::{DateTime, Datelike, Timelike, Utc};
use http::{header, Method, StatusCode};
use postgresql_commands::{pg_dump::PgDumpBuilder, CommandBuilder};
use serde::{Deserialize, Serialize};
use tower::ServiceBuilder;
use tower_http::{catch_panic::CatchPanicLayer, cors::CorsLayer};
use tracing::{debug, error, info, warn};

use crate::{
    metrics::Metrics,
    rotation::{backup_key_prefix, RotationError},
    state::AntBackingItUpState,
    storage_client::DatabaseParams,
};

pub mod crypto;
pub mod metrics;
mod rotation;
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

/// The databases backed up, hourly. Only these are recorded in metrics: a request names its own.
pub const SOURCE_PROJECTS: [&str; 2] = ["ant-data-farm", "ant-archive-db"];

async fn post_backup(
    State(AntBackingItUpState {
        root_dir,
        ant_archive,
        metrics,
        ..
    }): State<AntBackingItUpState>,
    Json(req): Json<BackupRequest>,
) -> Result<StatusCode, StatusCode> {
    let started = std::time::Instant::now();
    let result = run_backup(&root_dir, &ant_archive, &metrics, &req).await;
    if SOURCE_PROJECTS.contains(&req.source_project.as_str()) {
        crate::metrics::record_backup(
            &metrics,
            &req.source_project,
            result.is_ok(),
            started.elapsed(),
        );
    }
    result
}

/// Dumps the project's database and saves it to ant-archive, then rotates its older backups.
async fn run_backup(
    root_dir: &std::path::Path,
    ant_archive: &AntArchiveClient,
    metrics: &Metrics,
    req: &BackupRequest,
) -> Result<StatusCode, StatusCode> {
    // First, backup the remote database to a local file
    let db_params: DatabaseParams = match req.source_project.as_str() {
        "ant-data-farm" => DatabaseParams {
            host: dotenv::var("ANT_DATA_FARM_HOST").expect("No ANT_DATA_FARM_HOST variable"),
            port: dotenv::var("ANT_DATA_FARM_PORT")
                .expect("No ANT_DATA_FARM_PORT variable")
                .parse::<u16>()
                .expect("port was not u16"),
            db_name: ant_library::secret::load_secret("ant_data_farm_db").unwrap(),
            username: ant_library::secret::load_secret("ant_data_farm_user").unwrap(),
            password: ant_library::secret::load_secret("ant_data_farm_password").unwrap(),
        },
        p => {
            warn!("ANT-ERR-007: Unsupported project {p}");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };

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

    let cmd = pg_dump(&db_params, &local_sql_path);

    info!("Executing backup: {}", command_for_log(&cmd));

    // Awaited, not blocking one of the runtime's threads for the minutes a dump takes.
    let out = tokio::process::Command::from(cmd)
        .output()
        .await
        .map_err(|e| {
            error!(
                "ANT-ERR-008: pg_dump execution: {}",
                ant_library::errors::chain(&e)
            );
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    let stdout = String::from_utf8(out.stdout).map_err(|e| {
        error!(
            "ANT-ERR-009: stdout not utf8: {}",
            ant_library::errors::chain(&e)
        );
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let stderr = String::from_utf8(out.stderr).map_err(|e| {
        error!(
            "ANT-ERR-010: stdout not utf8: {}",
            ant_library::errors::chain(&e)
        );
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    if !out.status.success() {
        error!(
            "ANT-ERR-011: pg_dump failed.\nstdout: {}\nstderr: {}",
            stdout, stderr
        );
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }

    let md: std::fs::Metadata = std::fs::metadata(&local_sql_path).unwrap();

    {
        // Streamed from the file: read whole, a gigabyte dump pushed its 2GB host into swap.
        info!(
            "Saving {} backup SQL to ant-archive: {}",
            humansize::format_size(md.len(), humansize::DECIMAL),
            local_sql_path.display()
        );

        let key = format!(
            "{}pgdumpbackup.{}-{}-{}.{}-{}-{}.bak.sql.zip",
            backup_key_prefix(&req.source_project),
            now.year(),
            now.month(),
            now.day(),
            now.hour(),
            now.minute(),
            now.second()
        );

        rotation::save_backup(
            ant_archive,
            metrics,
            "b-typesofants",
            &req.source_project,
            &key,
            &local_sql_path,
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

    info!("Removing backup SQL: {}", local_sql_path.display());
    std::fs::remove_file(&local_sql_path)
        .unwrap_or_else(|_| panic!("removing pg_dump output: {}", local_sql_path.display()));

    rotation::rotate_backups(ant_archive, "b-typesofants", &req.source_project)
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
    rotation::rotate_backups(&ant_archive, "b-typesofants", &req.source_project)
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
    rotation::record_latest_backups(ant_archive, metrics, "b-typesofants").await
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

/// Dumps the database to `file`. The password goes in the command's environment, as PGPASSWORD.
fn pg_dump(db_params: &DatabaseParams, file: &std::path::Path) -> std::process::Command {
    PgDumpBuilder::new()
        .create()
        .clean()
        .if_exists()
        .serializable_deferrable()
        .dbname(&db_params.db_name)
        .username(&db_params.username)
        .pg_password(&db_params.password)
        .host(&db_params.host)
        .port(db_params.port)
        .file(file)
        .build()
}

/// The command, for logs: its program and arguments, never its environment, which holds the
/// password.
fn command_for_log(cmd: &std::process::Command) -> String {
    std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|part| format!("{part:?}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod test {
    use std::path::Path;

    use crate::storage_client::DatabaseParams;

    use super::{command_for_log, pg_dump};

    /// Logs go to ant-sawmill, which anyone with Grafana can read.
    #[test]
    fn command_for_log_shows_the_dump_without_the_password() {
        let params = DatabaseParams {
            host: "antworker000".to_string(),
            port: 7000,
            db_name: "typesofants".to_string(),
            username: "ant".to_string(),
            password: "hunter2".to_string(),
        };

        let logged = command_for_log(&pg_dump(&params, Path::new("/backups/dump.sql")));

        assert!(!logged.contains("hunter2"), "{logged}");
        assert!(
            logged.starts_with("\"pg_dump\"") && logged.contains("\"/backups/dump.sql\""),
            "{logged}"
        );
    }
}
