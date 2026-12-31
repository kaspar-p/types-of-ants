//! A service's installations, one directory per version, and the links that pick one: `current`,
//! what its unit runs, `previous`, and for ant-host-agent `last-good`, the last one that started.

use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::Context;
use tracing::{error, info, warn};

use crate::systemd::Systemd;

/// The agent's own service: it enables itself without waiting on its restart, and has a
/// rollback of its own.
pub const AGENT_SERVICE_ID: &str = ant_library::identity::MACHINE_SERVICE_ID;
pub const AGENT_UNIT: &str = "ant-host-agent.service";

/// Points `link` at `to`, replacing it in one rename, so nothing sees it missing.
pub fn symlink(link: &Path, to: &Path) -> Result<(), anyhow::Error> {
    info!(
        "Changing symlink {} to point to {}",
        link.display(),
        to.display()
    );
    let tmp_link = link.with_added_extension("new");

    info!("Creating temporary: {}", tmp_link.display());
    std::os::unix::fs::symlink(to, &tmp_link).context("creating <symlink>.new")?;

    info!("Renaming {} to {}", tmp_link.display(), link.display());
    std::fs::rename(&tmp_link, link).context("renaming <symlink>.new to <symlink>")?;

    Ok(())
}

/// Puts `link` back to `to`, or removes it when it pointed nowhere before.
pub fn restore_symlink(link: &Path, to: Option<&Path>) -> Result<(), anyhow::Error> {
    match to {
        Some(to) => symlink(link, to),
        None => match std::fs::remove_file(link) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).with_context(|| format!("remove {}", link.display())),
        },
    }
}

/// `installation`, of the service at `service_dir`, started: the version a rollback runs.
pub fn mark_last_good(service_dir: &Path, installation: &Path) -> Result<(), anyhow::Error> {
    symlink(&service_dir.join("last-good"), installation)
}

/// Points `current` at `installation` and starts the unit on it, from failed too: a version that
/// crashed ran the unit into its start limit, and systemd refuses to start it until it's reset.
/// False when it didn't start.
pub async fn run_again(
    systemd: &dyn Systemd,
    unit: &str,
    current: &Path,
    installation: &Path,
) -> Result<bool, anyhow::Error> {
    symlink(current, installation)?;
    systemd.reset_failed_unit(unit).await?;
    match systemd.restart_unit(unit).await? {
        Ok(()) => Ok(true),
        Err(e) => {
            warn!(
                "{unit} didn't start on {}: {}",
                installation.display(),
                ant_library::errors::chain(&e)
            );
            Ok(false)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RollBack {
    /// The last agent that started runs again.
    Running,
    /// No agent runs: there's no last good one, it's the one that fails, or it failed again.
    NothingStarted,
}

/// What `ant-host-agent-rollback` does when the agent's unit fails: runs the last agent that
/// started again.
pub async fn roll_back(
    systemd: &dyn Systemd,
    install_root: &Path,
) -> Result<RollBack, anyhow::Error> {
    let service_dir = install_root.join(AGENT_SERVICE_ID);
    let Ok(last_good) = std::fs::canonicalize(service_dir.join("last-good")) else {
        error!("ANT-ERR-176: {AGENT_UNIT} failed, and no agent ever started here to go back to");
        return Ok(RollBack::NothingStarted);
    };
    let current: Option<PathBuf> = std::fs::canonicalize(service_dir.join("current")).ok();
    if current.as_deref() == Some(last_good.as_path()) {
        error!(
            "ANT-ERR-177: {AGENT_UNIT} failed on {}, the last agent that started",
            last_good.display()
        );
        return Ok(RollBack::NothingStarted);
    }

    warn!("{AGENT_UNIT} failed, running {} again", last_good.display());
    match run_again(
        systemd,
        AGENT_UNIT,
        &service_dir.join("current"),
        &last_good,
    )
    .await?
    {
        true => Ok(RollBack::Running),
        false => {
            error!(
                "ANT-ERR-178: {AGENT_UNIT} failed, and so did {} again",
                last_good.display()
            );
            Ok(RollBack::NothingStarted)
        }
    }
}
