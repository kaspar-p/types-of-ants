//! What a storage node's blob routes send and take, which ant-archive-storage serves.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// The biggest request a node takes: a blob, wrapped in its TEK.
pub const MAX_BLOB_BYTES: u64 = 1024 * 1024 * 1024;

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
