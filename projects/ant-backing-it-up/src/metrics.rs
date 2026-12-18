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
        /// When the newest backup of each source project was saved to ant-archive, as a Unix
        /// timestamp. Alert on its age, it stops moving when backups stop succeeding.
        last_backup_timestamp_seconds: Family<BackupLabels, Gauge>,
        /// Seconds the latest backup of each source project took, from starting its dump to it
        /// saved or failed. Backups run hourly: one nearing an hour runs into the next.
        backup_duration_seconds: Family<BackupResultLabels, Gauge>,
        /// Bytes of the latest backup of each source project, compressed as it's uploaded,
        /// recorded whether or not it was saved.
        last_backup_size_bytes: Family<BackupLabels, Gauge>,
        /// The biggest backup ant-archive takes. Alert on a backup nearing it.
        backup_size_limit_bytes: Gauge,
    }
}

/// Records the size of the backup of `source_project` being uploaded, and the biggest that
/// ant-archive takes.
pub fn record_backup_size(metrics: &Metrics, source_project: &str, bytes: u64) {
    metrics
        .last_backup_size_bytes
        .get_or_create(&BackupLabels {
            source_project: source_project.to_string(),
        })
        .set(bytes as i64);
    metrics
        .backup_size_limit_bytes
        .set(ant_archive_client::MAX_OBJECT_BYTES as i64);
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

    /// A backup over ant-archive's limit is refused, so the alert compares one to the other.
    #[test]
    fn backups_record_their_size_and_ant_archives_limit() {
        let metrics = Metrics::register(&mut Registry::default());

        record_backup_size(&metrics, "ant-data-farm", 143_000_000);

        let size = metrics
            .last_backup_size_bytes
            .get_or_create(&BackupLabels {
                source_project: "ant-data-farm".to_string(),
            })
            .get();
        assert_eq!(size, 143_000_000);
        assert_eq!(
            metrics.backup_size_limit_bytes.get(),
            ant_archive_client::MAX_OBJECT_BYTES as i64
        );
    }
}
