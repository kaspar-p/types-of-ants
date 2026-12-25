use serde::{Deserialize, Serialize};

/// What a vacuum did: `POST /vacuum`, and every pass ant-archive runs itself.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct VacuumReport {
    /// Another instance holds the vacuum lease.
    pub already_running: bool,
    /// Nothing changed since the last vacuum, and it left nothing to retry.
    pub skipped: bool,
    pub placements_purged: usize,
    pub orphans_deleted: usize,
    /// ant-archive-db's rows of what's purged: placements, shards, chunks, objects and keys.
    pub rows_deleted: u64,
    /// Unreferenced placements and blobs still inside the grace period.
    pub deferred: usize,
    /// Deletes that failed. The next vacuum retries them.
    pub failures: Vec<String>,
    /// Placements and orphans not tried, their node having failed 3 deletes in a row. The next
    /// vacuum tries them again.
    pub skipped_unreachable: usize,
}
