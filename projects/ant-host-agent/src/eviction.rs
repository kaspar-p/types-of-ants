//! Old installations pile up on a host with every deploy. Eviction keeps what a rollback or a
//! pending deploy can still need, and deletes the rest with its tarball and docker image.

use std::{
    collections::HashSet,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::Context;
use tracing::{info, warn};

use crate::state::AntHostAgentState;

/// An installation that was deleted.
pub struct EvictedInstallation {
    pub path: PathBuf,
    pub version: String,
    /// Its docker image tag is left behind in dockerd and needs removing too: it had one, and no
    /// kept installation of the same version runs it.
    pub remove_docker_image: bool,
}

/// When an installation was made. Installations are never modified after install, so the
/// creation time orders them, unversioned `service.N` ones included.
fn created(path: &Path) -> Result<SystemTime, anyhow::Error> {
    let metadata = std::fs::metadata(path)?;
    Ok(metadata.created().or_else(|_| metadata.modified())?)
}

/// `{version}.{N}` is the N-th install of a version, older installs have no suffix.
fn version_of(install_name: &str) -> &str {
    match install_name.rsplit_once('.') {
        Some((version, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => version,
        _ => install_name,
    }
}

fn canonical_link(link: &Path) -> Option<PathBuf> {
    std::fs::symlink_metadata(link).ok()?;
    std::fs::canonicalize(link).ok()
}

/// The installations in `service_dir` that nothing needs any more. Kept are `current` and
/// `previous`, everything installed after `current` (replicated but not enabled yet), and the
/// newest installation before `previous`, which an unwind can target when the deploy in between
/// never finished. An installation an old-style `unit_file` symlinks into is kept too, or the unit
/// would dangle. Without a `current`, nothing is evictable.
pub fn evictable_installations(
    service_dir: &Path,
    unit_file: &Path,
) -> Result<Vec<PathBuf>, anyhow::Error> {
    let Some(current) = canonical_link(&service_dir.join("current")) else {
        return Ok(vec![]);
    };
    let previous = canonical_link(&service_dir.join("previous"));

    let mut installs: Vec<(PathBuf, SystemTime)> = vec![];
    for entry in std::fs::read_dir(service_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue; // current, previous, last-good and their .new temporaries are symlinks
        }
        let path = std::fs::canonicalize(entry.path())?;
        let created = created(&path)?;
        installs.push((path, created));
    }

    let created_of = |path: &Path| installs.iter().find(|(p, _)| p == path).map(|(_, c)| *c);
    let current_created = created_of(&current).context("current is not an installation")?;
    let anchor = previous.as_ref().unwrap_or(&current);
    let anchor_created = created_of(anchor).unwrap_or(current_created);

    let mut keep: HashSet<PathBuf> = HashSet::from([current.clone()]);
    keep.extend(previous.clone());
    // ant-host-agent's rollback runs it, however many deploys ago it started.
    keep.extend(canonical_link(&service_dir.join("last-good")));
    for (path, created) in &installs {
        if *created > current_created {
            keep.insert(path.clone());
        }
    }
    let before_anchor = installs
        .iter()
        .filter(|(path, created)| *created < anchor_created && !keep.contains(path))
        .max_by_key(|(_, created)| *created);
    if let Some((path, _)) = before_anchor {
        keep.insert(path.clone());
    }
    let unit_target_dir = std::fs::read_link(unit_file)
        .ok()
        .and_then(|target| target.parent().map(Path::to_path_buf))
        .and_then(|dir| std::fs::canonicalize(dir).ok());
    if let Some(dir) = unit_target_dir {
        keep.insert(dir);
    }

    let mut evictable: Vec<PathBuf> = installs
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| !keep.contains(path))
        .collect();
    evictable.sort();
    Ok(evictable)
}

/// Delete a service's evictable installations, and the uploaded tarball of each version no kept
/// installation uses, which is also whether its docker image goes.
pub fn evict_service(
    install_root: &Path,
    archive_root: &Path,
    unit_dir: &Path,
    service_id: &str,
) -> Result<Vec<EvictedInstallation>, anyhow::Error> {
    let service_dir = install_root.join(service_id);
    let unit_file = unit_dir.join(format!("{service_id}.service"));
    let mut evicted = vec![];
    for path in evictable_installations(&service_dir, &unit_file)? {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let has_docker_image = path.join("docker-image.tar").exists();
        std::fs::remove_dir_all(&path).with_context(|| format!("remove {}", path.display()))?;
        info!("Evicted installation {}", path.display());
        evicted.push(EvictedInstallation {
            path,
            version: version_of(&name).to_string(),
            remove_docker_image: has_docker_image,
        });
    }

    let mut kept_versions = HashSet::new();
    for entry in std::fs::read_dir(&service_dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            kept_versions.insert(version_of(&entry.file_name().to_string_lossy()).to_string());
        }
    }
    for e in &mut evicted {
        if kept_versions.contains(&e.version) {
            e.remove_docker_image = false;
            continue;
        }
        let tarball = archive_root.join(format!("deployment.{service_id}.{}.tar.gz", e.version));
        match std::fs::remove_file(&tarball) {
            Ok(()) => info!("Evicted tarball {}", tarball.display()),
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(err).with_context(|| format!("remove {}", tarball.display())),
        }
    }

    Ok(evicted)
}

/// Delete all of a retired service's installations, logs included, and its uploaded tarballs.
/// Its persisted data in ~/persist is left alone.
pub fn remove_service(
    install_root: &Path,
    archive_root: &Path,
    service_id: &str,
) -> Result<(), anyhow::Error> {
    let service_dir = install_root.join(service_id);
    match std::fs::remove_dir_all(&service_dir) {
        Ok(()) => info!("Removed {}", service_dir.display()),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("remove {}", service_dir.display())),
    }

    // The trailing dot keeps "ant-archive" from matching "ant-archive-db".
    let prefix = format!("deployment.{service_id}.");
    let archives = match std::fs::read_dir(archive_root) {
        Ok(archives) => archives,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("list {}", archive_root.display())),
    };
    for entry in archives {
        let path = entry?.path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if name.starts_with(&prefix) && name.ends_with(".tar.gz") {
            std::fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
            info!("Removed {}", path.display());
        }
    }

    Ok(())
}

/// Evict a service's old installations and their docker images. Failures are logged, never
/// fatal: a full disk is better than a failed deploy.
pub async fn evict(state: &AntHostAgentState, service_id: &str) {
    let evicted = match evict_service(
        &state.install_root_dir,
        &state.archive_root_dir,
        &state.unit_dir,
        service_id,
    ) {
        Ok(evicted) => evicted,
        Err(e) => {
            warn!("ANT-ERR-154: Failed to evict old installations of {service_id}: {e:#}");
            return;
        }
    };

    for e in evicted.iter().filter(|e| e.remove_docker_image) {
        let image = format!("{service_id}:{}", e.version);
        let removed = match crate::routes::service::docker() {
            Ok(docker) => docker
                .remove_image(
                    &image,
                    None::<bollard::query_parameters::RemoveImageOptions>,
                    None,
                )
                .await
                .map(|_| ())
                .map_err(anyhow::Error::from),
            Err(e) => Err(e),
        };
        match removed {
            Ok(()) => info!("Removed docker image {image}"),
            Err(err) => warn!("ANT-ERR-155: Failed to remove docker image {image}: {err:#}"),
        }
    }
}

/// On startup: evict every service, and clear the temporary directories of installs that died
/// partway.
pub async fn evict_all(state: &AntHostAgentState) {
    let tmp = state.archive_root_dir.join("tmp");
    match std::fs::remove_dir_all(&tmp) {
        Ok(()) => info!("Cleared {}", tmp.display()),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => warn!(
            "ANT-ERR-156: Failed to clear {}: {}",
            tmp.display(),
            ant_library::errors::chain(&e)
        ),
    }

    let services = match std::fs::read_dir(&state.install_root_dir) {
        Ok(services) => services,
        Err(e) => {
            warn!(
                "ANT-ERR-157: Failed to list installed services: {}",
                ant_library::errors::chain(&e)
            );
            return;
        }
    };
    for entry in services.flatten() {
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            evict(state, &entry.file_name().to_string_lossy()).await;
        }
    }
}

#[cfg(test)]
mod test {
    use std::{os::unix::fs::symlink, path::Path, thread::sleep, time::Duration};

    use tempfile::TempDir;

    use super::{evict_service, evictable_installations, remove_service};

    /// Installs `versions` of ant-on-the-web oldest first, with an uploaded tarball each, like
    /// /home/ant/service and the archive directory on a host.
    fn host(versions: &[&str]) -> (TempDir, TempDir) {
        let install_root = TempDir::new().unwrap();
        let archive_root = TempDir::new().unwrap();
        for v in versions {
            std::fs::create_dir_all(install_root.path().join("ant-on-the-web").join(v)).unwrap();
            let version = v.rsplit_once('.').unwrap().0;
            std::fs::write(
                archive_root
                    .path()
                    .join(format!("deployment.ant-on-the-web.{version}.tar.gz")),
                "",
            )
            .unwrap();
            // Distinct creation times, which order the installations.
            sleep(Duration::from_millis(10));
        }
        (install_root, archive_root)
    }

    fn link(install_root: &Path, name: &str, version: &str) {
        let service = install_root.join("ant-on-the-web");
        symlink(service.join(version), service.join(name)).unwrap();
    }

    fn names(paths: Vec<std::path::PathBuf>) -> Vec<String> {
        let mut names: Vec<String> = paths
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn evictable_installations_keep_current_previous_and_the_one_before() {
        let (install_root, _archives) = host(&["1.1", "2.1", "3.1", "4.1", "5.1"]);
        link(install_root.path(), "previous", "4.1");
        link(install_root.path(), "current", "5.1");

        let evictable = evictable_installations(
            &install_root.path().join("ant-on-the-web"),
            &install_root.path().join("no-such.service"),
        )
        .unwrap();

        assert_eq!(names(evictable), vec!["1.1", "2.1"]);
    }

    /// ant-host-agent's rollback runs the last version that started, however many deploys ago.
    #[test]
    fn evictable_installations_keep_the_last_good_installation() {
        let (install_root, _archives) = host(&["1.1", "2.1", "3.1", "4.1", "5.1"]);
        link(install_root.path(), "last-good", "1.1");
        link(install_root.path(), "previous", "4.1");
        link(install_root.path(), "current", "5.1");

        let evictable = evictable_installations(
            &install_root.path().join("ant-on-the-web"),
            &install_root.path().join("no-such.service"),
        )
        .unwrap();

        assert_eq!(names(evictable), vec!["2.1"]);
    }

    /// Replication installs a version before the deploy step enables it.
    #[test]
    fn evictable_installations_keep_installations_newer_than_current() {
        let (install_root, _archives) = host(&["1.1", "2.1", "3.1", "4.1", "5.1"]);
        link(install_root.path(), "previous", "1.1");
        link(install_root.path(), "current", "2.1");

        let evictable = evictable_installations(
            &install_root.path().join("ant-on-the-web"),
            &install_root.path().join("no-such.service"),
        )
        .unwrap();

        assert!(names(evictable).is_empty());
    }

    #[test]
    fn evictable_installations_without_current_is_nothing() {
        let (install_root, _archives) = host(&["1.1", "2.1", "3.1"]);

        let evictable = evictable_installations(
            &install_root.path().join("ant-on-the-web"),
            &install_root.path().join("no-such.service"),
        )
        .unwrap();

        assert!(evictable.is_empty());
    }

    /// Old units are symlinks into one version's directory, which must outlive the symlink.
    #[test]
    fn evictable_installations_keep_what_a_unit_file_links_into() {
        let (install_root, _archives) = host(&["1.1", "2.1", "3.1", "4.1", "5.1"]);
        link(install_root.path(), "previous", "4.1");
        link(install_root.path(), "current", "5.1");
        let unit = install_root.path().join("ant-on-the-web.service");
        symlink(
            install_root
                .path()
                .join("ant-on-the-web")
                .join("1.1")
                .join("ant-on-the-web.service"),
            &unit,
        )
        .unwrap();

        let evictable =
            evictable_installations(&install_root.path().join("ant-on-the-web"), &unit).unwrap();

        assert_eq!(names(evictable), vec!["2.1"]);
    }

    #[test]
    fn evict_service_removes_installations_and_their_tarballs() {
        let (install_root, archive_root) = host(&["1.1", "2.1", "3.1", "4.1", "5.1"]);
        link(install_root.path(), "previous", "4.1");
        link(install_root.path(), "current", "5.1");

        evict_service(
            install_root.path(),
            archive_root.path(),
            install_root.path(),
            "ant-on-the-web",
        )
        .unwrap();

        let service = install_root.path().join("ant-on-the-web");
        assert!(!service.join("1.1").exists());
        assert!(!service.join("2.1").exists());
        for kept in ["3.1", "4.1", "5.1"] {
            assert!(service.join(kept).exists(), "{kept} was evicted");
        }
        let tarball = |v: &str| {
            archive_root
                .path()
                .join(format!("deployment.ant-on-the-web.{v}.tar.gz"))
        };
        assert!(!tarball("1").exists());
        assert!(!tarball("2").exists());
        assert!(tarball("3").exists());
    }

    /// Installing a version twice makes 3.1 and 3.2, which share one tarball.
    #[test]
    fn evict_service_keeps_a_tarball_a_kept_installation_shares() {
        let (install_root, archive_root) = host(&["3.1", "1.1", "2.1", "3.2", "4.1"]);
        link(install_root.path(), "previous", "3.2");
        link(install_root.path(), "current", "4.1");

        evict_service(
            install_root.path(),
            archive_root.path(),
            install_root.path(),
            "ant-on-the-web",
        )
        .unwrap();

        let service = install_root.path().join("ant-on-the-web");
        assert!(!service.join("3.1").exists());
        assert!(archive_root
            .path()
            .join("deployment.ant-on-the-web.3.tar.gz")
            .exists());
    }

    /// A version installed twice, like a replication retried, is one docker image tag for both:
    /// evicting 889.1 mustn't remove the image current, 889.2, runs.
    #[test]
    fn evict_service_keeps_a_docker_image_a_kept_installation_shares() {
        let (install_root, archive_root) = host(&["888.1", "889.1", "889.2"]);
        let service = install_root.path().join("ant-on-the-web");
        for v in ["888.1", "889.1", "889.2"] {
            std::fs::write(service.join(v).join("docker-image.tar"), "").unwrap();
        }
        link(install_root.path(), "previous", "888.1");
        link(install_root.path(), "current", "889.2");

        let evicted = evict_service(
            install_root.path(),
            archive_root.path(),
            install_root.path(),
            "ant-on-the-web",
        )
        .unwrap();

        assert!(!service.join("889.1").exists());
        let images: Vec<&str> = evicted
            .iter()
            .filter(|e| e.remove_docker_image)
            .map(|e| e.version.as_str())
            .collect();
        assert!(images.is_empty(), "removes the images of {images:?}");
    }

    #[test]
    fn remove_service_removes_every_installation_and_tarball() {
        let install_root = TempDir::new().unwrap();
        let archive_root = TempDir::new().unwrap();
        for service in ["ant-archive", "ant-archive-db"] {
            std::fs::create_dir_all(install_root.path().join(service).join("1.1").join("logs"))
                .unwrap();
            for version in ["1", "2"] {
                std::fs::write(
                    archive_root
                        .path()
                        .join(format!("deployment.{service}.{version}.tar.gz")),
                    "",
                )
                .unwrap();
            }
        }

        remove_service(install_root.path(), archive_root.path(), "ant-archive").unwrap();

        assert!(!install_root.path().join("ant-archive").exists());
        assert!(!archive_root
            .path()
            .join("deployment.ant-archive.1.tar.gz")
            .exists());
        // A service whose name starts with the removed one keeps everything.
        assert!(install_root.path().join("ant-archive-db").exists());
        assert!(archive_root
            .path()
            .join("deployment.ant-archive-db.2.tar.gz")
            .exists());
    }

    /// Removing a service twice, or one that was never installed, is fine.
    #[test]
    fn remove_service_that_is_not_installed_is_ok() {
        let install_root = TempDir::new().unwrap();
        let archive_root = TempDir::new().unwrap();

        remove_service(install_root.path(), archive_root.path(), "ant-on-the-web").unwrap();
    }
}
