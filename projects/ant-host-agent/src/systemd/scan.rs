use std::path::{Path, PathBuf};

use ant_library::sd::writer::ServiceDiscoveryWriter;
use anthill_manifest::AnthillManifest;
use anyhow::Context;
use tracing::{debug, info, instrument, warn};
use zbus_systemd::{systemd1::ServiceProxy, zbus};

use crate::{installation::AGENT_SERVICE_ID, state::AntHostAgentState, systemd::slice::SLICE_NAME};

/// A deployed service on this host.
pub(crate) struct Installation {
    pub service_id: String,
    /// The `current` symlink, which every unit runs from and every deployment moves.
    pub dir: PathBuf,
    pub manifest: AnthillManifest,
}

/// Find a unit's deployed installation under `install_root`. The unit file itself can be a
/// leftover symlink into whichever version was live when units still were per-version, so its
/// location says nothing about what runs; `current` is what the unit runs.
pub(crate) fn installation(
    install_root: &Path,
    unit_name: &str,
) -> Result<Installation, anyhow::Error> {
    let service_id = unit_name
        .strip_suffix(".service")
        .with_context(|| format!("{unit_name} is not a .service unit"))?;
    let dir = install_root.join(service_id).join("current");
    let manifest = AnthillManifest::from_file(&dir.join("anthill.json"))
        .with_context(|| format!("no anthill.json in {}", dir.display()))?;

    Ok(Installation {
        service_id: service_id.to_string(),
        dir,
        manifest,
    })
}

/// Whether a typesofants registration is left over from a service no longer installed on this
/// host, like a renamed one. Unit state doesn't matter, a service whose unit failed may still be
/// running.
pub(crate) fn is_stale(install_root: &Path, service_id: &str) -> bool {
    !install_root.join(service_id).exists()
}

/// Deregister the stale typesofants registrations on one agent. Registrations are never removed
/// otherwise, so a renamed service stays discoverable forever.
async fn deregister_stale(install_root: &Path, sd: &ServiceDiscoveryWriter) {
    let registered = match sd.list_local_services().await {
        Ok(registered) => registered,
        Err(e) => {
            warn!("ANT-ERR-152: Failed to list registrations: {e:#}");
            return;
        }
    };

    let mut deregistered = Vec::new();
    for service_id in registered {
        if !is_stale(install_root, &service_id) {
            continue;
        }

        match sd.deregister_local_service(&service_id).await {
            Ok(()) => deregistered.push(service_id),
            Err(e) => warn!("ANT-ERR-153: Failed to deregister stale {service_id}: {e:#}"),
        }
    }

    info!(
        "Deregistered [{}] stale registrations: {}",
        deregistered.len(),
        deregistered.join(", ")
    );
}

/// Register the agent itself from its `current` installation. Restarting onto a new version, it
/// starts before its own unit is active, so the scan of active units misses it, and Consul would
/// keep the version before's registration, like a scheme of http for an agent now serving TLS.
pub async fn register_agent(state: &AntHostAgentState) -> Result<(), anyhow::Error> {
    let found = installation(
        &state.install_root_dir,
        &format!("{AGENT_SERVICE_ID}.service"),
    )?;
    crate::consul::register(state, &found.service_id, &found.manifest, &found.dir).await
}

/// On startup, scan for all ACTIVE systemd units in the typesofants slice and register them with
/// Consul, then deregister what's stale. Failures are non-fatal: the service may not be healthy yet
/// or Consul may not be up.
#[instrument(skip(state))]
pub async fn find_active_services(state: AntHostAgentState) -> Result<(), anyhow::Error> {
    let conn = zbus::Connection::system()
        .await
        .context("systemd connection")?;
    let manager = zbus_systemd::systemd1::ManagerProxy::new(&conn)
        .await
        .context("manager init")?;

    let units = manager
        .list_units_by_patterns(vec!["active".to_string()], vec!["*.service".to_string()])
        .await
        .context("list units")?;

    let mut registered = Vec::new();

    info!("Scanning units to find typesofants related services...");
    for unit in units {
        debug!("Considering: {:?}", unit);
        let (unit_name, _, _, _, _, _, unit_path, ..) = unit;

        let service_proxy = match ServiceProxy::builder(&conn).path(&unit_path).build().await {
            Ok(proxy) => proxy,
            Err(e) => {
                debug!(
                    "Skipping {unit_name} due to failing to build service proxy: {}",
                    ant_library::errors::chain(&e)
                );
                continue;
            }
        };

        match service_proxy.slice().await {
            Ok(s) if s == SLICE_NAME => {
                let found = match installation(&state.install_root_dir, &unit_name) {
                    Ok(found) => found,
                    Err(e) => {
                        warn!("ANT-ERR-151: Skipping {unit_name}, no deployed installation: {e:#}");
                        continue;
                    }
                };

                info!("Found typesofants service: {}", found.service_id);
                if let Err(e) =
                    crate::consul::register(&state, &found.service_id, &found.manifest, &found.dir)
                        .await
                {
                    warn!(
                        "ANT-ERR-036: Failed to register {} with Consul on startup: {e:#}",
                        found.service_id
                    );
                }
                registered.push(found.service_id);
            }
            r => {
                debug!("Skipping {unit_name} due to not included in {SLICE_NAME}: {r:?}");
                continue;
            }
        }
    }

    info!(
        "Registered [{}] active typesofants services with Consul: {}",
        registered.len(),
        registered.join(", ")
    );

    deregister_stale(&state.install_root_dir, &state.sd).await;

    Ok(())
}

#[cfg(test)]
mod test {
    use std::fs;

    use anthill_manifest::AnthillCluster;
    use tempfile::TempDir;

    use super::{installation, is_stale};

    /// A service with two installed versions where `current` points at the newer one, like
    /// /home/ant/service/<service> on a host.
    fn install_root() -> TempDir {
        let root = TempDir::new().unwrap();
        let service = root.path().join("ant-measuring-the-database");

        let old = service.join("545-2026-5-17-22-6-d75254e6");
        fs::create_dir_all(&old).unwrap();
        fs::write(
            old.join("anthill.json"),
            r#"{ "project": "ant-measuring-the-database", "build": "makefile" }"#,
        )
        .unwrap();

        let new = service.join("663-2026-11-26-15-30-0123abcd.1");
        fs::create_dir_all(&new).unwrap();
        fs::write(
            new.join("anthill.json"),
            r#"{ "project": "ant-measuring-the-database", "build": "makefile", "cluster": "global_infrastructure" }"#,
        )
        .unwrap();

        std::os::unix::fs::symlink(&new, service.join("current")).unwrap();
        root
    }

    #[test]
    fn installation_reads_the_current_version() {
        let root = install_root();

        let found = installation(root.path(), "ant-measuring-the-database.service").unwrap();

        assert_eq!(found.service_id, "ant-measuring-the-database");
        assert!(matches!(
            found.manifest.cluster,
            AnthillCluster::GlobalInfrastructure
        ));
    }

    #[test]
    fn installation_without_current_is_an_error() {
        let root = install_root();
        fs::remove_file(
            root.path()
                .join("ant-measuring-the-database")
                .join("current"),
        )
        .unwrap();

        assert!(installation(root.path(), "ant-measuring-the-database.service").is_err());
    }

    #[test]
    fn registration_without_installation_is_stale() {
        let root = install_root();

        assert!(is_stale(root.path(), "ant-lumberjack.service.ant"));
    }

    #[test]
    fn registration_with_installation_is_kept() {
        let root = install_root();

        assert!(!is_stale(root.path(), "ant-measuring-the-database"));
    }

    /// The service directory is what marks it as installed, even if its `current` is broken.
    #[test]
    fn registration_with_broken_current_is_kept() {
        let root = install_root();
        fs::remove_file(
            root.path()
                .join("ant-measuring-the-database")
                .join("current"),
        )
        .unwrap();

        assert!(!is_stale(root.path(), "ant-measuring-the-database"));
    }
}
