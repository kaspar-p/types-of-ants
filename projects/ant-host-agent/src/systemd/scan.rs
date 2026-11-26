use std::path::{Path, PathBuf};

use anthill_manifest::AnthillManifest;
use anyhow::Context;
use tracing::{debug, info, instrument, warn};
use zbus_systemd::{systemd1::ServiceProxy, zbus};

use crate::{state::AntHostAgentState, systemd::slice::SLICE_NAME};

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

/// On startup, scan for all ACTIVE systemd units in the typesofants slice and register them with
/// Consul. Failures are non-fatal: the service may not be healthy yet or Consul may not be up.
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

        let service_proxy = match ServiceProxy::builder(&conn).path(&unit_path)?.build().await {
            Ok(proxy) => proxy,
            Err(e) => {
                debug!("Skipping {unit_name} due to failing to build service proxy: {e}");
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

    Ok(())
}

#[cfg(test)]
mod test {
    use std::fs;

    use anthill_manifest::AnthillCluster;
    use tempfile::TempDir;

    use super::installation;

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
}
