use std::path::PathBuf;

use crate::{err::AntArchiveStorageError, metrics::Metrics, routes::blobs::bytes_on_disk};

#[derive(Clone)]
pub struct AntArchiveStorageState {
    pub root: PathBuf,
    pub metrics: Metrics,
}

impl AntArchiveStorageState {
    /// The state of a node storing its blobs under `root`. The blobs already there count as stored:
    /// bytes_stored starts from them, so a deleted blob written before the start doesn't take it
    /// below what's on disk.
    pub async fn load(root: PathBuf, metrics: Metrics) -> Result<Self, AntArchiveStorageError> {
        let stored = bytes_on_disk(&root).await?;
        metrics.bytes_stored.set(stored as i64);
        Ok(AntArchiveStorageState { root, metrics })
    }
}
