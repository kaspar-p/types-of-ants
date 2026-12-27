use ant_archive_client::{AntArchiveClient, AntArchiveClientError};
use chrono::Utc;
use std::{future::Future, path::Path};
use tracing::info;

use crate::{
    metrics::{BackupLabels, Metrics},
    slots::{SlotEntry, Slots},
};

#[derive(Debug, thiserror::Error)]
pub(crate) enum RotationError {
    #[error("{0:?} isn't a database in Consul, whose backups are taken")]
    UnsupportedProject(String),

    #[error("the backups' store")]
    Store(#[source] Box<dyn std::error::Error + Send + Sync>),

    /// Something else deleted the backup between listing and deleting it, so another rotation
    /// may be running at the same time.
    #[error("backup {0} was listed but already deleted")]
    AlreadyDeleted(String),
}

/// How much of a backup is read and sent at once: memory holds a few of these, not the dump.
const UPLOAD_CHUNK: usize = 4 * 1024 * 1024;

/// Where backups are stored: ant-archive, or the storage nodes for ant-archive-db's. Rotation
/// works the same on both, and is tested without either.
pub trait BackupStore {
    type Error: std::error::Error + Send + Sync + 'static;

    fn list_backups(
        &self,
        key_prefix: &str,
    ) -> impl Future<Output = Result<Vec<SlotEntry>, Self::Error>> + Send;

    /// Stores the file at `path`.
    fn put_backup(
        &self,
        key: &str,
        path: &Path,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Returns false if there was no backup at `key`.
    fn delete_backup(&self, key: &str) -> impl Future<Output = Result<bool, Self::Error>> + Send;
}

/// The ant-archive bucket backups are stored in.
#[derive(Clone)]
pub struct ArchiveBucket {
    pub client: AntArchiveClient,
    pub bucket: &'static str,
}

impl BackupStore for ArchiveBucket {
    type Error = AntArchiveClientError;

    async fn list_backups(
        &self,
        key_prefix: &str,
    ) -> Result<Vec<SlotEntry>, AntArchiveClientError> {
        Ok(self
            .client
            .list_objects(self.bucket, key_prefix)
            .await?
            .into_iter()
            .map(|o| SlotEntry {
                id: o.id,
                key: o.key,
                created: o.created_at,
            })
            .collect())
    }

    /// Read as it's sent: a backup can be bigger than memory.
    async fn put_backup(&self, key: &str, path: &Path) -> Result<(), AntArchiveClientError> {
        let file = tokio::fs::File::open(path).await?;
        let length = file.metadata().await?.len();
        let chunks = tokio_util::io::ReaderStream::with_capacity(file, UPLOAD_CHUNK);
        self.client
            .put_object(self.bucket, key, chunks, length)
            .await
    }

    async fn delete_backup(&self, key: &str) -> Result<bool, AntArchiveClientError> {
        self.client.delete(self.bucket, key).await
    }
}

fn backup_labels(source_project: &str) -> BackupLabels {
    BackupLabels {
        source_project: source_project.to_string(),
    }
}

/// Stores a backup of `source_project`, then records it as the project's newest.
pub(crate) async fn save_backup<S: BackupStore>(
    store: &S,
    metrics: &Metrics,
    source_project: &str,
    key: &str,
    path: &Path,
) -> Result<(), S::Error> {
    store.put_backup(key, path).await?;
    metrics
        .last_backup_timestamp_seconds
        .get_or_create(&backup_labels(source_project))
        .set(Utc::now().timestamp());
    Ok(())
}

/// Records the newest stored backup of each of `projects`, so the timestamp survives a restart.
pub(crate) async fn record_latest_backups<S: BackupStore>(
    store: &S,
    metrics: &Metrics,
    projects: &[&str],
) -> Result<(), S::Error> {
    for project in projects {
        let backups = store.list_backups(&backup_key_prefix(project)).await?;
        if let Some(newest) = backups.iter().map(|b| b.created).max() {
            metrics
                .last_backup_timestamp_seconds
                .get_or_create(&backup_labels(project))
                .set(newest.timestamp());
        }
    }
    Ok(())
}

/// Ends in a slash, so one project's prefix never matches another project whose name starts
/// with it.
pub fn backup_key_prefix(source_project: &str) -> String {
    format!("ant-backing-it-up/backups/{}/", source_project)
}

/// Rotates `source_project`'s backups, one of `databases`, every database ant-backing-it-up backs
/// up: a name that isn't one, or whose key prefix overlaps one's, deletes nothing.
pub(crate) async fn rotate_backups<S: BackupStore>(
    store: &S,
    source_project: &str,
    databases: &[String],
) -> Result<(), RotationError> {
    if !databases.iter().any(|database| database == source_project) {
        return Err(RotationError::UnsupportedProject(
            source_project.to_string(),
        ));
    }

    info!("Slotting backup jobs...");
    let backups = store
        .list_backups(&backup_key_prefix(source_project))
        .await
        .map_err(|e| RotationError::Store(Box::new(e)))?;

    let slots = Slots::new(&backups);

    info!("Filled slots:\n{}", slots.print());
    for backup in slots.unused_backups {
        info!(
            "Deleting unused backup {} ({} @ {})",
            backup.key,
            backup.id,
            backup.created.to_rfc2822()
        );

        if !store
            .delete_backup(&backup.key)
            .await
            .map_err(|e| RotationError::Store(Box::new(e)))?
        {
            return Err(RotationError::AlreadyDeleted(backup.key.clone()));
        }
    }

    Ok(())
}

#[cfg(test)]
mod test {
    use std::sync::Mutex;

    use ant_archive_client::AntArchiveClientError;
    use chrono::{DateTime, Duration, Utc};
    use pretty_assertions::assert_eq;
    use prometheus_client::registry::Registry;
    use std::path::Path;

    use crate::{
        metrics::{BackupLabels, Metrics},
        rotation::{
            record_latest_backups, rotate_backups, save_backup, BackupStore, RotationError,
        },
        slots::{SlotEntry, Slots},
    };

    /// Behaves like ant-archive: objects are listed by key prefix and deleted by key.
    struct FakeArchive {
        objects: Mutex<Vec<SlotEntry>>,
        /// Listed, but already deleted by the time rotation tries to delete them.
        stale: Vec<SlotEntry>,
    }

    impl FakeArchive {
        fn new(objects: Vec<SlotEntry>) -> Self {
            FakeArchive {
                objects: Mutex::new(objects),
                stale: vec![],
            }
        }

        fn keys(&self) -> Vec<String> {
            let mut keys: Vec<String> = self
                .objects
                .lock()
                .unwrap()
                .iter()
                .map(|o| o.key.clone())
                .collect();
            keys.sort();
            keys
        }
    }

    impl BackupStore for FakeArchive {
        type Error = AntArchiveClientError;

        async fn list_backups(
            &self,
            key_prefix: &str,
        ) -> Result<Vec<SlotEntry>, AntArchiveClientError> {
            Ok(self
                .objects
                .lock()
                .unwrap()
                .iter()
                .chain(self.stale.iter())
                .filter(|o| o.key.starts_with(key_prefix))
                .cloned()
                .collect())
        }

        async fn put_backup(&self, key: &str, _path: &Path) -> Result<(), AntArchiveClientError> {
            self.objects.lock().unwrap().push(SlotEntry {
                id: format!("object-{key}"),
                key: key.to_string(),
                created: Utc::now(),
            });
            Ok(())
        }

        async fn delete_backup(&self, key: &str) -> Result<bool, AntArchiveClientError> {
            let mut objects = self.objects.lock().unwrap();
            let before = objects.len();
            objects.retain(|o| o.key != key);
            Ok(objects.len() < before)
        }
    }

    fn t0() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    /// Hourly backups for `project`, with object ids that differ from their keys like
    /// ant-archive's do.
    fn hourly_backups(project: &str, hours: i64) -> Vec<SlotEntry> {
        (0..hours)
            .map(|h| SlotEntry {
                id: format!("object-{project}-{h}"),
                key: format!("ant-backing-it-up/backups/{project}/pgdumpbackup.{h}.bak.sql"),
                created: t0() + Duration::hours(h),
            })
            .collect()
    }

    fn kept_keys(backups: &[SlotEntry]) -> Vec<String> {
        let slots = Slots::new(backups);
        let mut keys: Vec<String> = backups
            .iter()
            .filter(|b| !slots.unused_backups.contains(b))
            .map(|b| b.key.clone())
            .collect();
        keys.sort();
        keys
    }

    fn last_backup(metrics: &Metrics, project: &str) -> Option<i64> {
        metrics
            .last_backup_timestamp_seconds
            .get(&BackupLabels {
                source_project: project.to_string(),
            })
            .map(|g| g.get())
    }

    #[tokio::test]
    async fn saved_backups_record_when_they_were_saved() {
        let archive = FakeArchive::new(vec![]);
        let metrics = Metrics::register(&mut Registry::default());
        let before = Utc::now().timestamp();

        save_backup(
            &archive,
            &metrics,
            "ant-data-farm",
            "ant-backing-it-up/backups/ant-data-farm/pgdumpbackup.0.bak.sql",
            Path::new("dump.sql"),
        )
        .await
        .unwrap();

        assert_eq!(archive.keys().len(), 1);
        let last = last_backup(&metrics, "ant-data-farm").expect("no last backup");
        assert!(last >= before && last <= Utc::now().timestamp());
    }

    /// After a restart the gauge starts at the newest stored backup, not empty until the next
    /// one an hour later.
    #[tokio::test]
    async fn latest_backups_are_recorded_from_the_archive() {
        let mut backups = hourly_backups("ant-data-farm", 5);
        backups.reverse();
        let archive = FakeArchive::new(backups);
        let metrics = Metrics::register(&mut Registry::default());

        record_latest_backups(&archive, &metrics, &["ant-data-farm"])
            .await
            .unwrap();

        assert_eq!(
            last_backup(&metrics, "ant-data-farm"),
            Some((t0() + Duration::hours(4)).timestamp())
        );
    }

    /// A project without backups has no timestamp, so an absent() alert fires instead of the age
    /// of a backup that never happened.
    #[tokio::test]
    async fn latest_backups_skip_projects_without_backups() {
        let archive = FakeArchive::new(vec![]);
        let metrics = Metrics::register(&mut Registry::default());

        record_latest_backups(&archive, &metrics, &["ant-data-farm"])
            .await
            .unwrap();

        assert_eq!(last_backup(&metrics, "ant-data-farm"), None);
    }

    #[tokio::test]
    async fn rotation_deletes_unused_backups_from_the_archive() {
        let backups = hourly_backups("ant-data-farm", 24 * 3);
        let archive = FakeArchive::new(backups.clone());

        rotate_backups(&archive, "ant-data-farm", &databases())
            .await
            .unwrap();

        assert_eq!(archive.keys(), kept_keys(&backups));
    }

    #[tokio::test]
    async fn rotation_ignores_projects_whose_names_share_a_prefix() {
        let other_project = hourly_backups("ant-data-farm-2", 24 * 3);
        let mut backups = hourly_backups("ant-data-farm", 24 * 3);
        backups.extend(other_project.clone());
        let archive = FakeArchive::new(backups);

        rotate_backups(&archive, "ant-data-farm", &databases())
            .await
            .unwrap();

        let mut other_keys: Vec<String> = other_project.iter().map(|b| b.key.clone()).collect();
        other_keys.sort();
        assert_eq!(
            archive
                .keys()
                .into_iter()
                .filter(|k| k.starts_with("ant-backing-it-up/backups/ant-data-farm-2/"))
                .collect::<Vec<_>>(),
            other_keys
        );
    }

    #[tokio::test]
    async fn rotation_fails_when_an_unused_backup_was_already_deleted() {
        let mut backups = hourly_backups("ant-data-farm", 24 * 3);
        let gone = backups.remove(0);
        let mut archive = FakeArchive::new(backups);
        archive.stale.push(gone.clone());

        let res = rotate_backups(&archive, "ant-data-farm", &databases()).await;

        assert!(
            matches!(&res, Err(RotationError::AlreadyDeleted(key)) if *key == gone.key),
            "got {res:?}"
        );
    }

    /// The databases in Consul, as ant-backing-it-up asks for them.
    fn databases() -> Vec<String> {
        vec!["ant-data-farm".to_string(), "ant-archive-db".to_string()]
    }

    /// Only a database in Consul is rotated: a name that isn't one, or whose prefix matches one's
    /// backups, never deletes anything.
    #[tokio::test]
    async fn rotation_rejects_projects_that_arent_databases() {
        let backups = hourly_backups("ant-data-farm", 24 * 3);
        let archive = FakeArchive::new(backups.clone());

        for project in ["", "ant-data", "ant-data-farm/", "ant-notary-db"] {
            let res = rotate_backups(&archive, project, &databases()).await;

            assert!(
                matches!(&res, Err(RotationError::UnsupportedProject(p)) if p == project),
                "project {project:?} got {res:?}"
            );
        }

        let mut all_keys: Vec<String> = backups.iter().map(|b| b.key.clone()).collect();
        all_keys.sort();
        assert_eq!(archive.keys(), all_keys);
    }
}
