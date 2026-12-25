use std::{path::PathBuf, sync::Arc};

use ant_library::sd::reader::ServiceDiscovery;

use crate::{metrics::Metrics, rotation::ArchiveBucket, storage_nodes::StorageNodes};

#[derive(Clone)]
pub struct AntBackingItUpState {
    pub sd: Arc<ServiceDiscovery>,
    pub root_dir: PathBuf,
    pub ant_archive: ArchiveBucket,
    /// ant-archive-db's backups, which ant-archive can't hold.
    pub storage_nodes: StorageNodes,
    pub metrics: Metrics,
    pub http: reqwest::Client,
    /// Names ant-backing-it-up to the databases' hands.
    pub hand_token: String,
}
