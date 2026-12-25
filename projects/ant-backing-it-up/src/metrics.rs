use std::time::Duration;

use ant_library::metrics::{Family, Gauge};
use prometheus_client::encoding::EncodeLabelSet;

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct BackupLabels {
    pub source_project: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct BackupResultLabels {
    pub source_project: String,
    /// "saved", or "failed".
    pub result: String,
}

ant_library::metrics! {
    pub struct Metrics {
        /// When the newest backup of each source project was saved to its destination, as a Unix
        /// timestamp. Alert on its age, it stops moving when backups stop succeeding.
        last_backup_timestamp_seconds: Family<BackupLabels, Gauge>,
        /// Seconds the latest backup of each source project took, from starting its dump to it
        /// saved or failed. Backups run hourly: one nearing an hour runs into the next.
        backup_duration_seconds: Family<BackupResultLabels, Gauge>,
        /// Bytes of the latest backup of each source project, compressed as it's uploaded,
        /// recorded whether or not it was saved.
        last_backup_size_bytes: Family<BackupLabels, Gauge>,
        /// The biggest backup of each source project its store takes: ant-archive's, or a storage
        /// node's for ant-archive-db. Alert on a backup nearing it.
        backup_size_limit_bytes: Family<BackupLabels, Gauge>,
    }
}

/// Records the size of the backup of `source_project` being uploaded, and `limit`, the biggest
/// its store takes.
pub fn record_backup_size(metrics: &Metrics, source_project: &str, bytes: u64, limit: u64) {
    let labels = BackupLabels {
        source_project: source_project.to_string(),
    };
    metrics
        .last_backup_size_bytes
        .get_or_create(&labels)
        .set(bytes as i64);
    metrics
        .backup_size_limit_bytes
        .get_or_create(&labels)
        .set(limit as i64);
}

/// Records how long a backup of `source_project` took, and whether it was saved.
pub fn record_backup(metrics: &Metrics, source_project: &str, saved: bool, took: Duration) {
    metrics
        .backup_duration_seconds
        .get_or_create(&BackupResultLabels {
            source_project: source_project.to_string(),
            result: if saved { "saved" } else { "failed" }.to_string(),
        })
        .set(took.as_secs() as i64);
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use ant_library::metrics::Registry;

    use super::{record_backup, record_backup_size, BackupLabels, BackupResultLabels, Metrics};

    fn duration(metrics: &Metrics, result: &str) -> i64 {
        metrics
            .backup_duration_seconds
            .get_or_create(&BackupResultLabels {
                source_project: "ant-data-farm".to_string(),
                result: result.to_string(),
            })
            .get()
    }

    /// Each backup's time stays on the dashboard until the next, saved or not: a backup taking
    /// close to its hour shows before they start overlapping.
    #[test]
    fn backups_record_how_long_they_took_by_project_and_result() {
        let metrics = Metrics::register(&mut Registry::default());

        record_backup(&metrics, "ant-data-farm", true, Duration::from_secs(563));
        record_backup(
            &metrics,
            "ant-data-farm",
            false,
            Duration::from_millis(140_400),
        );

        assert_eq!(duration(&metrics, "saved"), 563);
        assert_eq!(duration(&metrics, "failed"), 140);
    }

    /// A backup over its store's limit is refused, so the alert compares one to the other.
    #[test]
    fn backups_record_their_size_and_their_stores_limit() {
        let metrics = Metrics::register(&mut Registry::default());

        record_backup_size(&metrics, "ant-data-farm", 143_000_000, 2_000_000_000);
        record_backup_size(&metrics, "ant-archive-db", 21_000_000, 1_000_000_000);

        let labels = |project: &str| BackupLabels {
            source_project: project.to_string(),
        };
        let size = |project| {
            metrics
                .last_backup_size_bytes
                .get_or_create(&labels(project))
                .get()
        };
        let limit = |project| {
            metrics
                .backup_size_limit_bytes
                .get_or_create(&labels(project))
                .get()
        };
        assert_eq!(size("ant-data-farm"), 143_000_000);
        assert_eq!(limit("ant-data-farm"), 2_000_000_000);
        assert_eq!(size("ant-archive-db"), 21_000_000);
        assert_eq!(limit("ant-archive-db"), 1_000_000_000);
    }
}
