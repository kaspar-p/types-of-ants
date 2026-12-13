use std::{path::PathBuf, sync::Arc};

use ant_archive_client::AntArchiveClient;
use ant_fs_client::AntFsClient;
use ant_library::sd::reader::ServiceDiscovery;

use crate::{metrics::Metrics, storage_client::AntBackingItUpStorageClient};

#[derive(Clone)]
pub struct AntBackingItUpState {
    pub sd: Arc<ServiceDiscovery>,
    pub root_dir: PathBuf,
    pub ant_fs: AntFsClient,
    pub ant_archive: AntArchiveClient,
    pub db: AntBackingItUpStorageClient,
    pub metrics: Metrics,
    pub http: reqwest::Client,
    /// Names ant-backing-it-up to the databases' hands.
    pub hand_token: String,
}
