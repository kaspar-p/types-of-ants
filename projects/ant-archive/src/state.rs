use std::sync::Arc;

use ant_archive_db::AntArchiveDb;
use ant_library::{http, rng::Rng, sd::reader::ServiceDiscovery};

use crate::metrics::Metrics;

/// Copies of each chunk an upload places when ANT_ARCHIVE_REPLICATION_FACTOR doesn't say.
pub const DEFAULT_REPLICATION_FACTOR: i32 = ant_library::env::DEFAULT_REPLICATION_FACTOR as i32;

#[derive(Clone)]
pub struct AntArchiveState {
    pub db: AntArchiveDb,
    pub sd: Arc<ServiceDiscovery>,
    /// ant-archive-storage's nodes, reached as this process's identity.
    pub storage: Arc<http::Client>,
    pub rng: Arc<dyn Rng>,
    pub metrics: Metrics,

    pub chunk_size: usize,
    /// How many copies of each chunk an upload places, each on its own storage node.
    pub replication_factor: i32,

    /// How long an object stays on storage nodes after no key points to it, so uploads and
    /// reads in progress aren't cut off.
    pub vacuum_grace: chrono::Duration,
    /// Unique to this process, to hold leases on jobs shared with other instances.
    pub instance_id: String,
}
