use std::{path::Path, time::Duration};

use anyhow::Context;
use tokio::time::sleep;
use tracing::{info, instrument, warn};
use zbus_systemd::{systemd1::ManagerProxy, zbus};

pub mod memory;
pub mod rollback;
pub mod scan;
pub mod slice;

pub use slice::SLICE_NAME;

/// What the routes ask of systemd. The host's is `DbusSystemd`, tests use a stand-in that keeps
/// unit states in memory, like ant-zookeeper's `Dns`.
#[async_trait::async_trait]
pub trait Systemd: Send + Sync + std::fmt::Debug {
    /// Enables the unit file at `path`, linking it into systemd. A missing file is only warned of.
    async fn enable_unit_file(&self, path: &Path) -> Result<(), anyhow::Error>;

    /// Disables `unit`, so it doesn't start on boot. One that isn't installed is already disabled.
    async fn disable_unit_file(&self, unit: &str) -> Result<(), anyhow::Error>;

    /// Stops `unit`. One that isn't loaded is already stopped.
    async fn stop_unit(&self, unit: &str) -> Result<(), anyhow::Error>;

    /// Clears `unit`'s failed state. systemd keeps reporting a failed unit, even with its unit
    /// file gone, until this.
    async fn reset_failed_unit(&self, unit: &str) -> Result<(), anyhow::Error>;

    /// Reads the unit files again, like `systemctl daemon-reload`.
    async fn reload(&self) -> Result<(), anyhow::Error>;

    /// Whether `unit` is running. One systemd doesn't know isn't.
    async fn is_active(&self, unit: &str) -> Result<bool, anyhow::Error>;

    /// Restarts `unit` and waits until it runs, or fails to.
    async fn restart_unit(&self, unit: &str)
        -> Result<Result<(), SystemdUnitError>, anyhow::Error>;

    /// Asks systemd to restart `unit`, without waiting for it: the agent's own restart stops the
    /// process that would wait.
    async fn queue_restart_unit(&self, unit: &str) -> Result<(), anyhow::Error>;
}

/// The host's systemd, over D-Bus. It connects for each call, like `systemctl`, so the agent
/// starts on a machine without a system bus, like a Mac in dev.
#[derive(Debug)]
pub struct DbusSystemd;

impl DbusSystemd {
    async fn manager(&self) -> Result<ManagerProxy<'static>, anyhow::Error> {
        let conn = zbus::Connection::system()
            .await
            .context("systemd connection")?;
        ManagerProxy::new(&conn).await.context("manager init")
    }
}

/// Whether `e` is systemd saying there's no such unit.
fn no_such_unit(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::MethodError(name, _, _)
        if name.as_str() == "org.freedesktop.systemd1.NoSuchUnit")
}

#[async_trait::async_trait]
impl Systemd for DbusSystemd {
    async fn enable_unit_file(&self, path: &Path) -> Result<(), anyhow::Error> {
        info!("Enabling service...");
        match self
            .manager()
            .await?
            .enable_unit_files(vec![path.to_string_lossy().to_string()], false, true)
            .await
        {
            Ok(unit) => info!("Enabled unit: {unit:?}"),
            Err(e) if no_such_unit(&e) => warn!("No such unit file: {}", path.display()),
            Err(e) => {
                return Err(
                    anyhow::Error::from(e).context(format!("enable unit file {}", path.display()))
                );
            }
        }
        Ok(())
    }

    async fn disable_unit_file(&self, unit: &str) -> Result<(), anyhow::Error> {
        info!("Disabling service {unit}...");
        match self
            .manager()
            .await?
            .disable_unit_files(vec![unit.to_string()], false)
            .await
        {
            Ok(job) => info!("Service disabled: {job:?}"),
            Err(zbus::Error::MethodError(name, msg, _)) => {
                info!("No such service running: {name}, {msg:?}. Ignoring...");
            }
            Err(e) => return Err(anyhow::Error::from(e).context(format!("disable {unit}"))),
        }
        Ok(())
    }

    async fn stop_unit(&self, unit: &str) -> Result<(), anyhow::Error> {
        match self
            .manager()
            .await?
            .stop_unit(unit.to_string(), "replace".to_string())
            .await
        {
            Ok(_) => Ok(()),
            // Already gone, e.g. a retired service whose unit was removed before.
            Err(e) if no_such_unit(&e) => {
                info!("{unit} is not loaded, nothing to stop");
                Ok(())
            }
            Err(e) => Err(anyhow::Error::from(e).context(format!("stop {unit}"))),
        }
    }

    async fn reset_failed_unit(&self, unit: &str) -> Result<(), anyhow::Error> {
        match self
            .manager()
            .await?
            .reset_failed_unit(unit.to_string())
            .await
        {
            Ok(()) => Ok(()),
            // systemd has already forgotten it, nothing to reset.
            Err(e) if no_such_unit(&e) => Ok(()),
            Err(e) => Err(anyhow::Error::from(e).context(format!("reset failed {unit}"))),
        }
    }

    async fn reload(&self) -> Result<(), anyhow::Error> {
        self.manager()
            .await?
            .reload()
            .await
            .context("daemon reload")
    }

    async fn is_active(&self, unit: &str) -> Result<bool, anyhow::Error> {
        let units = self
            .manager()
            .await?
            .list_units_by_names(vec![unit.to_string()])
            .await
            .context("list units")?;
        Ok(units
            .first()
            .is_some_and(|(_, _, _, active_state, ..)| active_state == "active"))
    }

    async fn restart_unit(
        &self,
        unit: &str,
    ) -> Result<Result<(), SystemdUnitError>, anyhow::Error> {
        restart_unit(&self.manager().await?, unit).await
    }

    async fn queue_restart_unit(&self, unit: &str) -> Result<(), anyhow::Error> {
        info!("Queueing a restart of {unit}...");
        self.manager()
            .await?
            .restart_unit(unit.to_string(), "replace".to_string())
            .await
            .with_context(|| format!("restart {unit}"))?;
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SystemdUnitError {
    #[error("unit failed to start")]
    UnitFailedToStart,
    #[error("unit in unrecognized state [loaded: `{0}`, active: `{1}`] ")]
    UnrecognizedState(String, String),
    #[error("unit took too long to start")]
    UnitTookTooLongToStart,
}

#[instrument(skip(manager))]
pub async fn restart_unit(
    manager: &ManagerProxy<'_>,
    unit_name: &str,
) -> Result<Result<(), SystemdUnitError>, anyhow::Error> {
    info!("Starting unit...");
    // Never a reload: a unit with tls.reload's ExecReload would keep the version before running.
    manager
        .restart_unit(unit_name.to_string(), "replace".to_string())
        .await
        .context("systemd restart")?;

    let mut queued = true;
    while queued {
        info!("Polling for job to start.");
        queued = manager
            .list_jobs()
            .await
            .context("list systemd jobs")?
            .iter()
            .any(|(_, some_unit_name, _, _, _, _)| *some_unit_name == unit_name);

        sleep(Duration::from_millis(500)).await;
    }

    const MAX_TRIES: i32 = 500;
    let mut tries = 0;
    let mut activating = true;
    while activating && tries < MAX_TRIES {
        let units = manager
            .list_units_by_names(vec![unit_name.to_string()])
            .await
            .context("list units")?;
        let unit = units.first().unwrap();
        let (_, _, loaded_state, active_state, _, _, _, _, _, _) = unit;

        info!("Polling for job to activate: {unit:?}");
        activating = match (loaded_state.as_str(), active_state.as_str()) {
            ("loaded", "activating") => true,
            ("loaded", "active") => false,
            (_, "failed") => {
                return Ok(Err(SystemdUnitError::UnitFailedToStart));
            }
            (loaded_state, active_state) => {
                return Ok(Err(SystemdUnitError::UnrecognizedState(
                    loaded_state.to_string(),
                    active_state.to_string(),
                )));
            }
        };

        tries += 1;
        sleep(Duration::from_millis(500)).await;
    }

    if tries >= MAX_TRIES {
        info!("{unit_name} took over {MAX_TRIES} polling attempts to start!");
        return Ok(Err(SystemdUnitError::UnitTookTooLongToStart));
    }

    Ok(Ok(()))
}
