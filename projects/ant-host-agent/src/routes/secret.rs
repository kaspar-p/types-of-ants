use std::{
    fs::{DirBuilder, OpenOptions, Permissions},
    io::{ErrorKind, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::PathBuf,
};

use ant_library::routes::Routes;
use anyhow::Context;
use axum::{
    body::Bytes,
    extract::{Query, State},
    response::IntoResponse,
    routing::{delete, get, post},
    Json,
};
use hyper::StatusCode;
use serde::{Deserialize, Serialize};
use tracing::info;

use crate::{
    err::AntHostAgentError,
    routes::service::{service_credstore_dir, validate_path_component},
    state::AntHostAgentState,
};

/// The query of `POST /secret/secret`. The body is the secret's raw bytes: it may be text or key
/// material, the application reads it with `load_secret` and parses it as its format.
#[derive(Serialize, Deserialize)]
pub struct PutSecretRequest {
    pub service_id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize)]
pub struct DeleteSecretRequest {
    pub service_id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize)]
pub struct GetSecretRequest {
    pub service_id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize)]
pub struct GetSecretResponse {
    pub exists: bool,
}

/// `{credstore}/{service_id}/{name}.secret`, the path a unit's `LoadCredential=` reads.
fn secret_path(
    state: &AntHostAgentState,
    service_id: &str,
    name: &str,
) -> Result<PathBuf, AntHostAgentError> {
    validate_path_component("service_id", service_id)?;
    validate_path_component("name", name)?;

    Ok(service_credstore_dir(&state.credstore_dir, service_id)
        .join(ant_library::secret::file_name(name)))
}

/// Write a secret readable only by root, replacing any existing one. The value is written to a
/// temporary file first, so a service never loads a half-written secret.
async fn put_secret(
    State(state): State<AntHostAgentState>,
    Query(req): Query<PutSecretRequest>,
    value: Bytes,
) -> Result<impl IntoResponse, AntHostAgentError> {
    let path = secret_path(&state, &req.service_id, &req.name)?;
    let dir = path.parent().expect("secret path has a service directory");

    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("create {}", dir.display()))?;
    // An existing directory keeps its mode on create, so set it explicitly.
    std::fs::set_permissions(dir, Permissions::from_mode(0o700))
        .with_context(|| format!("chmod {}", dir.display()))?;

    let tmp = dir.join(format!(".{}.secret.tmp", req.name));
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .with_context(|| format!("open {}", tmp.display()))?;
        file.set_permissions(Permissions::from_mode(0o600))?;
        file.write_all(&value)?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, &path).with_context(|| format!("rename to {}", path.display()))?;

    info!("Wrote secret [{}] for [{}]", req.name, req.service_id);
    Ok((StatusCode::OK, "Secret written."))
}

/// Remove a secret. Succeeds when it doesn't exist.
async fn delete_secret(
    State(state): State<AntHostAgentState>,
    Json(req): Json<DeleteSecretRequest>,
) -> Result<impl IntoResponse, AntHostAgentError> {
    let path = secret_path(&state, &req.service_id, &req.name)?;

    match std::fs::remove_file(&path) {
        Ok(()) => info!("Deleted secret [{}] for [{}]", req.name, req.service_id),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(anyhow::Error::from(e).context("delete secret").into()),
    }

    Ok((StatusCode::OK, "Secret deleted."))
}

/// Whether a secret exists. There is deliberately no way to read its value back.
async fn get_secret(
    State(state): State<AntHostAgentState>,
    Query(req): Query<GetSecretRequest>,
) -> Result<impl IntoResponse, AntHostAgentError> {
    let path = secret_path(&state, &req.service_id, &req.name)?;
    let exists = std::fs::exists(&path).context("check secret")?;

    Ok((StatusCode::OK, Json(GetSecretResponse { exists })))
}

pub fn routes() -> Routes<AntHostAgentState> {
    Routes::new()
        .get("/secret", get(get_secret))
        .post("/secret", post(put_secret))
        .delete("/secret", delete(delete_secret))
}
