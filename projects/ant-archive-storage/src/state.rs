use std::path::PathBuf;

use crate::metrics::Metrics;

#[derive(Clone)]
pub struct AntArchiveStorageState {
    pub root: PathBuf,
    pub metrics: Metrics,
}

impl AntArchiveStorageState {
    pub fn new(root: PathBuf, metrics: Metrics) -> Self {
        AntArchiveStorageState { root, metrics }
    }
}
