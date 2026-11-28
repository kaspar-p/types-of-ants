use ant_library::metrics::{Family, Gauge};
use prometheus_client::encoding::EncodeLabelSet;

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct BackupLabels {
    pub source_project: String,
}

ant_library::metrics! {
    pub struct Metrics {
        /// When the newest backup of each source project was saved to ant-archive, as a Unix
        /// timestamp. Alert on its age, it stops moving when backups stop succeeding.
        last_backup_timestamp_seconds: Family<BackupLabels, Gauge>,
    }
}
