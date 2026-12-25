use crate::{
    codec::BlobHandle,
    err::AntArchiveStorageError,
    metrics::PhaseLabels,
    namespace::{Namespace, SYSTEM_PREFIX},
    state::AntArchiveStorageState,
};
use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Key, Nonce,
};
use ant_library::{
    metrics::Telemetry,
    routes::Routes,
    secret::{format::UserHashes, load_secret},
};
use anyhow::Context;
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, FromRequestParts, Path, Query, RawPathParams, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::{delete, get, head, put},
    Json, Router,
};
use axum_extra::{
    headers::{authorization::Basic, Authorization},
    TypedHeader,
};
use chrono::{DateTime, Utc};
use http::request::Parts;
use http::{header, StatusCode};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{ErrorKind, Write};
use std::{path::Path as FsPath, path::PathBuf};
use tokio::io::AsyncReadExt;
use tokio_util::io::ReaderStream;
use tower::ServiceBuilder;
use tower_http::{catch_panic::CatchPanicLayer, limit::RequestBodyLimitLayer};
use tracing::{debug, info};

/// A blob on disk, named by its key's hash, `sha256(storage_key)`.
#[derive(Debug, Serialize, Deserialize)]
pub struct Blob {
    pub hash: String,
    /// From the file beside the blob. None for a blob written before keys were kept.
    pub key: Option<String>,
    /// Bytes on disk, from the file's metadata: listing never reads a blob, so one that no longer
    /// reads is still listed, and deleted.
    pub size: u64,
    pub modified: DateTime<Utc>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ListBlobsResponse {
    /// Sorted by hash.
    pub blobs: Vec<Blob>,
    /// Pass as `after` to get the next page. None on the last page.
    pub next: Option<String>,
}

/// Compute the sharded path of a blob in `main` for a given storage key:
/// `{root}/blobs/{h[0..2]}/{h[2..4]}/{h}` where h = hex(sha256(key)).
pub fn blob_path(root: &FsPath, storage_key: &str) -> PathBuf {
    hash_path(&Namespace::Main.blobs_dir(root), &key_hash(storage_key))
}

fn key_hash(storage_key: &str) -> String {
    base16ct::lower::encode_string(&Sha256::digest(storage_key.as_bytes()))
}

/// The file beside a blob holding its key, which a listing returns.
fn key_path(blob: &FsPath) -> PathBuf {
    blob.with_extension("key")
}

/// The blob's bytes on disk, none if there's no blob. From its metadata, without reading it:
/// deleting and listing must work on a blob whose bytes no longer read, only reads need them.
async fn on_disk_size(path: &FsPath) -> Result<Option<u64>, AntArchiveStorageError> {
    match tokio::fs::metadata(path).await {
        Ok(metadata) => Ok(Some(metadata.len())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(AntArchiveStorageError::InternalServerError(
            "ANT-ERR-169",
            Some(e.into()),
        )),
    }
}

/// `hash` must satisfy `is_blob_hash`, so it can't escape its namespace's blobs directory, `dir`.
fn hash_path(dir: &FsPath, hash: &str) -> PathBuf {
    dir.join(&hash[0..2]).join(&hash[2..4]).join(hash)
}

fn is_hex(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_blob_hash(s: &str) -> bool {
    s.len() == 64 && is_hex(s)
}

/// Names in `dir` that satisfy `keep`, sorted. A missing directory has no names.
async fn sorted_names(
    dir: &FsPath,
    keep: impl Fn(&str) -> bool,
) -> Result<Vec<String>, AntArchiveStorageError> {
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => {
            return Err(AntArchiveStorageError::InternalServerError(
                "ANT-ERR-141",
                Some(e.into()),
            ));
        }
    };

    let mut names = vec![];
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|e| AntArchiveStorageError::InternalServerError("ANT-ERR-142", Some(e.into())))?
    {
        if let Some(name) = entry.file_name().to_str() {
            if keep(name) {
                names.push(name.to_string());
            }
        }
    }
    names.sort();
    Ok(names)
}

/// Bytes of every blob under `root`, in every namespace, from their metadata: what the node
/// stores, however long it has run. Temporary files of PUTs in flight and keys aren't blobs.
pub(crate) async fn bytes_on_disk(root: &FsPath) -> Result<u64, AntArchiveStorageError> {
    let is_shard_dir = |name: &str| name.len() == 2 && is_hex(name);

    let mut bytes = 0;
    for namespace in Namespace::on_disk(root).await? {
        let blobs_dir = namespace.blobs_dir(root);
        for h2 in sorted_names(&blobs_dir, is_shard_dir).await? {
            for h4 in sorted_names(&blobs_dir.join(&h2), is_shard_dir).await? {
                let dir = blobs_dir.join(&h2).join(&h4);
                for hash in sorted_names(&dir, is_blob_hash).await? {
                    // None when deleted since the directory was read.
                    bytes += on_disk_size(&dir.join(&hash)).await?.unwrap_or(0);
                }
            }
        }
    }
    Ok(bytes)
}

struct BasicAuth(Authorization<Basic>);

impl<S: Send + Sync> FromRequestParts<S> for BasicAuth {
    type Rejection = AntArchiveStorageError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Option::<TypedHeader<Authorization<Basic>>>::from_request_parts(parts, state)
            .await
            .ok()
            .flatten()
            .map(|TypedHeader(auth)| BasicAuth(auth))
            .ok_or(AntArchiveStorageError::AccessDenied)
    }
}

/// Lets the user in to `namespace`. One not granted it is refused like an unknown one: a user
/// can't tell a namespace it may not use from a wrong password.
fn authenticate(
    auth: &Authorization<Basic>,
    namespace: &Namespace,
) -> Result<(), AntArchiveStorageError> {
    let users = load_secret("ant_archive_storage_auth")
        .and_then(|secret| secret.parse::<UserHashes>())
        .context("Failed to read auth secret")?;

    match users.find(auth.0.username(), auth.0.password()) {
        Some(user) if user.grants(namespace.name()) => Ok(()),
        _ => Err(AntArchiveStorageError::AccessDenied),
    }
}

/// The blobs directory of the request's namespace, its user let in: `main` at `/{storage_key}`,
/// a system namespace at `/{namespace}/{storage_key}`.
struct Granted {
    dir: PathBuf,
}

/// The request's key, in its namespace's blobs directory, its user let in.
struct GrantedKey {
    dir: PathBuf,
    key: String,
}

/// The request's namespace's directory, and its key if the route has one.
async fn grant(
    parts: &mut Parts,
    state: &AntArchiveStorageState,
) -> Result<(PathBuf, Option<String>), AntArchiveStorageError> {
    let BasicAuth(auth) = BasicAuth::from_request_parts(parts, state).await?;
    let params = RawPathParams::from_request_parts(parts, state)
        .await
        .map_err(|e| AntArchiveStorageError::BadRequest(e.body_text()))?;
    let param = |name: &str| {
        params
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.to_string())
    };

    let key = param("storage_key");
    let namespace = match param("namespace") {
        None => Namespace::Main,
        Some(name) => Namespace::system(&name).ok_or_else(|| {
            AntArchiveStorageError::BadRequest(format!("{name} is not a namespace"))
        })?,
    };
    if namespace == Namespace::Main && key.as_deref().is_some_and(|k| k.starts_with(SYSTEM_PREFIX))
    {
        return Err(AntArchiveStorageError::BadRequest(format!(
            "a key in main can't start with {SYSTEM_PREFIX}"
        )));
    }

    authenticate(&auth, &namespace)?;
    Ok((namespace.blobs_dir(&state.root), key))
}

impl FromRequestParts<AntArchiveStorageState> for Granted {
    type Rejection = AntArchiveStorageError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AntArchiveStorageState,
    ) -> Result<Self, Self::Rejection> {
        let (dir, _) = grant(parts, state).await?;
        Ok(Granted { dir })
    }
}

impl FromRequestParts<AntArchiveStorageState> for GrantedKey {
    type Rejection = AntArchiveStorageError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AntArchiveStorageState,
    ) -> Result<Self, Self::Rejection> {
        let (dir, key) = grant(parts, state).await?;
        let key = key.ok_or_else(|| {
            AntArchiveStorageError::InternalServerError(
                "ANT-ERR-205",
                Some(anyhow::anyhow!("a key's route has no storage_key")),
            )
        })?;
        Ok(GrantedKey { dir, key })
    }
}

/// Parse an HTTP Range header value (bytes=start-end, bytes=start-, bytes=-suffix)
/// against a known size. Returns (start, end) inclusive, or None if the
/// range is invalid or unsatisfiable.
fn parse_range(range_header: &str, size: u64) -> Option<(u64, u64)> {
    let s = range_header.strip_prefix("bytes=")?;

    if let Some(suffix) = s.strip_prefix('-') {
        let n: u64 = suffix.parse().ok()?;
        if n == 0 {
            return None;
        }
        let start = size.saturating_sub(n);
        return Some((start, size - 1));
    }

    let (start_str, end_str) = s.split_once('-')?;
    let start: u64 = start_str.parse().ok()?;
    let end = if end_str.is_empty() {
        size.saturating_sub(1)
    } else {
        end_str.parse().ok()?
    };

    if size == 0 || start > end || end >= size {
        return None;
    }
    Some((start, end))
}

async fn tmp_dir(state: &AntArchiveStorageState) -> Result<PathBuf, tokio::io::Error> {
    let dir = state.root.join("_tmpdir");
    tokio::fs::create_dir_all(&dir).await?;
    Ok(dir)
}

async fn put_blob(
    GrantedKey {
        dir,
        key: storage_key,
    }: GrantedKey,
    State(state): State<AntArchiveStorageState>,
    headers: HeaderMap,
    body: Body,
) -> Result<impl IntoResponse, AntArchiveStorageError> {
    let tek_hex = headers
        .get("x-ant-tek")
        .ok_or_else(|| AntArchiveStorageError::BadRequest("X-Ant-Tek header missing".to_string()))?
        .to_str()
        .map_err(|_| {
            AntArchiveStorageError::BadRequest("X-Ant-Tek header is not valid UTF-8".to_string())
        })?;

    let mut tek = [0u8; 32];
    base16ct::lower::decode(tek_hex, &mut tek).map_err(|_| {
        AntArchiveStorageError::BadRequest("X-Ant-Tek header is not valid hex".to_string())
    })?;

    // Each phase's time, in metrics and one debug line at the end: what a slow PUT spends its
    // time on.
    let started = std::time::Instant::now();
    let outer = body
        .collect()
        .await
        .context("Failed to read request body")?
        .to_bytes()
        .to_vec();
    let received = started.elapsed();

    // Decrypt outer with TEK to validate the inner blob in memory; discard both after.
    let Some((tek_nonce, outer_ciphertext)) = outer.split_first_chunk::<12>() else {
        return Err(AntArchiveStorageError::BadRequest(
            "outer blob too short to contain TEK nonce".to_string(),
        ));
    };
    let tek_cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(tek));
    {
        tek_cipher
            .decrypt(&Nonce::from(*tek_nonce), outer_ciphertext)
            .map_err(|_| AntArchiveStorageError::BadRequest("TEK decryption failed".to_string()))?;
    }
    let checked = started.elapsed();

    let dest = hash_path(&dir, &key_hash(&storage_key));
    info!("PUT blob: {storage_key}");

    let old_size = on_disk_size(&dest).await?;

    let tmp_dir = tmp_dir(&state).await.context("failed to create tmp dir")?;
    let tmp = tempfile::NamedTempFile::new_in(&tmp_dir).context("Failed to create tmp file")?;
    let tmp_path = tmp.path().to_path_buf();

    // On error, tmp drops and auto-deletes the file.
    let write = BlobHandle::write(&tmp_path, outer.as_slice()).await?;
    let written = started.elapsed();

    let new_size = on_disk_size(&tmp_path)
        .await?
        .context("blob written, then not found")?;

    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .context("Failed to create blob dir")?;
    }

    // Before the blob, so a blob that's there always has its key.
    write_key(&tmp_dir, &dest, &storage_key)?;

    // Atomically move to final destination; TempPath auto-deletes if persist fails.
    tmp.into_temp_path()
        .persist(&dest)
        .context("Failed to persist blob")?;

    if let Some(old) = old_size {
        state.metrics.bytes_stored.dec_by(old as i64);
    }
    state.metrics.bytes_stored.inc_by(new_size as i64);
    let renamed = started.elapsed() - written;
    for (phase, took) in [
        ("receive", received),
        ("check", checked - received),
        ("copy", write.copy),
        ("fsync", write.fsync),
        ("rename", renamed),
    ] {
        state
            .metrics
            .blob_put_phase_seconds
            .get_or_create(&PhaseLabels {
                phase: phase.to_string(),
            })
            .observe(took.as_secs_f64());
    }
    debug!(
        "PUT {storage_key} timings: {} bytes, received {}ms, checked {}ms, written {}ms, \
         renamed {}ms, total {}ms",
        outer.len(),
        received.as_millis(),
        (checked - received).as_millis(),
        (written - checked).as_millis(),
        renamed.as_millis(),
        started.elapsed().as_millis()
    );
    Ok(StatusCode::CREATED)
}

async fn get_blob(
    GrantedKey {
        dir,
        key: storage_key,
    }: GrantedKey,
    headers: HeaderMap,
) -> Result<Response, AntArchiveStorageError> {
    let started = std::time::Instant::now();
    let path = hash_path(&dir, &key_hash(&storage_key));

    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound => AntArchiveStorageError::NotFound(storage_key.clone()),
            _ => AntArchiveStorageError::InternalServerError("ANT-ERR-111", Some(e.into())),
        })?;

    let mut handle = BlobHandle::open(file).await?;
    let size = handle.size;

    if let Some(range_val) = headers.get(header::RANGE) {
        let range_str = range_val.to_str().unwrap_or("");
        let Some((start, end)) = parse_range(range_str, size) else {
            return Err(AntArchiveStorageError::RangeNotSatisfiable);
        };

        handle.seek(start).await?;
        let range_len = end - start + 1;
        let content_range = format!("bytes {start}-{end}/{size}");

        return Ok(Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_LENGTH, range_len)
            .header(header::CONTENT_RANGE, content_range)
            .body(Body::from_stream(timed(
                ReaderStream::new(handle.take(range_len)),
                format!("GET {storage_key} bytes {start}-{end}"),
                started,
            )))
            .context("Failed to build range response")?);
    }

    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, size)
        .body(Body::from_stream(timed(
            ReaderStream::new(handle),
            format!("GET {storage_key}"),
            started,
        )))
        .context("Failed to build response")?)
}

/// `stream`, which logs how long it took once it's sent: the request's own log line is written
/// when the response starts, before its body is.
fn timed<S>(
    stream: S,
    what: String,
    started: std::time::Instant,
) -> impl futures::Stream<Item = S::Item> + Send + 'static
where
    S: futures::Stream + Send + 'static,
    S::Item: Send + 'static,
{
    use futures::StreamExt;
    let sent = futures::stream::once(async move {
        debug!("{what} timings: sent {}ms", started.elapsed().as_millis());
    })
    .filter_map(|()| async { None });
    stream.chain(sent)
}

async fn head_blob(
    GrantedKey {
        dir,
        key: storage_key,
    }: GrantedKey,
) -> Result<Response, AntArchiveStorageError> {
    let path = hash_path(&dir, &key_hash(&storage_key));

    let size = BlobHandle::size(&path).await?;

    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, size)
        .body(Body::empty())
        .context("Failed to build head response")?)
}

async fn delete_blob(
    GrantedKey {
        dir,
        key: storage_key,
    }: GrantedKey,
    State(state): State<AntArchiveStorageState>,
) -> Result<impl IntoResponse, AntArchiveStorageError> {
    info!("DELETE blob: {storage_key}");
    remove_blob(
        &state,
        &hash_path(&dir, &key_hash(&storage_key)),
        &storage_key,
    )
    .await
}

/// For blobs in `main` whose storage key the caller doesn't know, e.g. ones found by `list_blobs`
/// that no placement points to.
async fn delete_blob_by_hash(
    BasicAuth(auth): BasicAuth,
    State(state): State<AntArchiveStorageState>,
    Path(hash): Path<String>,
) -> Result<impl IntoResponse, AntArchiveStorageError> {
    authenticate(&auth, &Namespace::Main)?;

    if !is_blob_hash(&hash) {
        return Err(AntArchiveStorageError::BadRequest(
            "hash must be 64 lowercase hex characters".to_string(),
        ));
    }

    info!("DELETE blob by hash: {hash}");
    remove_blob(
        &state,
        &hash_path(&Namespace::Main.blobs_dir(&state.root), &hash),
        &hash,
    )
    .await
}

async fn remove_blob(
    state: &AntArchiveStorageState,
    path: &FsPath,
    name: &str,
) -> Result<StatusCode, AntArchiveStorageError> {
    let size = on_disk_size(path)
        .await?
        .ok_or_else(|| AntArchiveStorageError::NotFound(name.to_string()))?;

    tokio::fs::remove_file(path)
        .await
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound => AntArchiveStorageError::NotFound(name.to_string()),
            _ => AntArchiveStorageError::InternalServerError("ANT-ERR-112", Some(e.into())),
        })?;

    state.metrics.bytes_stored.dec_by(size as i64);

    match tokio::fs::remove_file(key_path(path)).await {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            return Err(AntArchiveStorageError::InternalServerError(
                "ANT-ERR-206",
                Some(e.into()),
            ))
        }
        _ => {}
    }
    Ok(StatusCode::OK)
}

/// Writes `key` beside the blob at `blob`, through a temporary file in `tmp_dir`, so a key is
/// there whole or not at all.
fn write_key(tmp_dir: &FsPath, blob: &FsPath, key: &str) -> Result<(), AntArchiveStorageError> {
    let mut tmp = tempfile::NamedTempFile::new_in(tmp_dir).context("Failed to create tmp file")?;
    tmp.write_all(key.as_bytes())
        .context("Failed to write key")?;
    tmp.as_file().sync_all().context("Failed to sync key")?;
    tmp.into_temp_path()
        .persist(key_path(blob))
        .context("Failed to persist key")?;
    Ok(())
}

/// The key beside the blob at `blob`, none if it has none.
async fn read_key(blob: &FsPath) -> Result<Option<String>, AntArchiveStorageError> {
    match tokio::fs::read_to_string(key_path(blob)).await {
        Ok(key) => Ok(Some(key)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(AntArchiveStorageError::InternalServerError(
            "ANT-ERR-207",
            Some(e.into()),
        )),
    }
}

/// The biggest request a node takes: a blob, wrapped in its TEK.
pub const MAX_BLOB_BYTES: u64 = 1024 * 1024 * 1024;

const DEFAULT_LIST_LIMIT: usize = 1000;
const MAX_LIST_LIMIT: usize = 100_000;

#[derive(Deserialize)]
struct ListBlobsQuery {
    /// Only list blobs whose hash sorts after this one.
    after: Option<String>,
    limit: Option<usize>,
    /// Only list blobs whose key starts with this.
    prefix: Option<String>,
}

/// Walks the namespace's sharded blob directories in order, so pages are sorted by hash and
/// `after` can skip whole directories instead of reading them.
async fn list_blobs(
    Granted { dir: blobs_dir }: Granted,
    Query(query): Query<ListBlobsQuery>,
) -> Result<Json<ListBlobsResponse>, AntArchiveStorageError> {
    let limit = query.limit.unwrap_or(DEFAULT_LIST_LIMIT);
    if limit == 0 || limit > MAX_LIST_LIMIT {
        return Err(AntArchiveStorageError::BadRequest(format!(
            "limit must be between 1 and {MAX_LIST_LIMIT}"
        )));
    }
    if let Some(after) = &query.after {
        if !is_blob_hash(after) {
            return Err(AntArchiveStorageError::BadRequest(
                "after must be 64 lowercase hex characters".to_string(),
            ));
        }
    }
    let after = query.after.as_deref().unwrap_or("");

    let is_shard_dir = |name: &str| name.len() == 2 && is_hex(name);

    // One extra, to know whether there's another page.
    let mut blobs: Vec<Blob> = vec![];
    'walk: for h2 in sorted_names(&blobs_dir, is_shard_dir).await? {
        if h2.as_str() < &after[..after.len().min(2)] {
            continue;
        }

        for h4 in sorted_names(&blobs_dir.join(&h2), is_shard_dir).await? {
            if format!("{h2}{h4}").as_str() < &after[..after.len().min(4)] {
                continue;
            }

            let dir = blobs_dir.join(&h2).join(&h4);
            let prefix = format!("{h2}{h4}");
            let hashes =
                sorted_names(&dir, |name| is_blob_hash(name) && name.starts_with(&prefix)).await?;

            for hash in hashes {
                if hash.as_str() <= after {
                    continue;
                }

                let path = dir.join(&hash);
                // Skip blobs deleted since the directory was read.
                let (size, modified) = match tokio::fs::metadata(&path).await {
                    Ok(metadata) => (
                        metadata.len(),
                        metadata.modified().map_err(|e| {
                            AntArchiveStorageError::InternalServerError(
                                "ANT-ERR-143",
                                Some(e.into()),
                            )
                        })?,
                    ),
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    Err(e) => {
                        return Err(AntArchiveStorageError::InternalServerError(
                            "ANT-ERR-144",
                            Some(e.into()),
                        ));
                    }
                };

                let key = read_key(&path).await?;
                if let Some(prefix) = &query.prefix {
                    if !key
                        .as_deref()
                        .is_some_and(|k| k.starts_with(prefix.as_str()))
                    {
                        continue;
                    }
                }

                blobs.push(Blob {
                    hash,
                    key,
                    size,
                    modified: DateTime::<Utc>::from(modified),
                });
                if blobs.len() > limit {
                    break 'walk;
                }
            }
        }
    }

    let next = if blobs.len() > limit {
        blobs.truncate(limit);
        blobs.last().map(|b| b.hash.clone())
    } else {
        None
    };

    Ok(Json(ListBlobsResponse { blobs, next }))
}

/// The API, its requests counted and timed in `telemetry`.
pub fn make_routes(
    state: AntArchiveStorageState,
    telemetry: &Telemetry,
) -> Result<Router, anyhow::Error> {
    let routes = Routes::new()
        .get("/", get(list_blobs))
        // Before `/{storage_key}`, whose trailing slash it is.
        .get("/{namespace}/", get(list_blobs))
        .delete("/blobs/{hash}", delete(delete_blob_by_hash))
        .put("/{storage_key}", put(put_blob))
        .get("/{storage_key}", get(get_blob))
        .head("/{storage_key}", head(head_blob))
        .delete("/{storage_key}", delete(delete_blob))
        .put("/{namespace}/{storage_key}", put(put_blob))
        .get("/{namespace}/{storage_key}", get(get_blob))
        .head("/{namespace}/{storage_key}", head(head_blob))
        .delete("/{namespace}/{storage_key}", delete(delete_blob))
        .build();
    let app = telemetry.instrument(routes).with_state(state).layer(
        ServiceBuilder::new()
            .layer(ant_library::middleware::http_log_layer())
            .layer(CatchPanicLayer::custom(
                ant_library::middleware::catch_panic,
            ))
            .layer(ServiceBuilder::new().layer(axum::middleware::from_fn(
                ant_library::middleware::print_request_response,
            )))
            .layer(DefaultBodyLimit::disable())
            .layer(RequestBodyLimitLayer::new(MAX_BLOB_BYTES as usize)),
    );

    Ok(app)
}
