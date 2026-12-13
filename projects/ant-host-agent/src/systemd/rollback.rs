//! The unit that runs the last ant-host-agent that started when the agent's unit fails, as its
//! `OnFailure=`. It runs `ant-host-agent-rollback` from that version's installation, `last-good`,
//! so a version that can't start, like a binary for another architecture, can't break it.

use std::path::Path;

use anyhow::Context;
use tracing::info;

use crate::systemd::Systemd;

pub const ROLLBACK_UNIT: &str = "ant-host-agent-rollback.service";

fn rollback_unit_content() -> &'static str {
    "[Unit]
Description=Runs the last ant-host-agent that started, when the agent fails

[Service]
Type=oneshot
EnvironmentFile=/home/ant/service/ant-host-agent/last-good/.env
WorkingDirectory=/home/ant/service/ant-host-agent/last-good
ExecStart=/home/ant/service/ant-host-agent/last-good/ant-host-agent-rollback
"
}

/// On startup, writes the rollback unit into `unit_dir`. No `[Install]`: nothing starts it but
/// the agent's `OnFailure=`, which systemd finds once it reads the unit files again.
pub async fn ensure_rollback_unit(
    systemd: &dyn Systemd,
    unit_dir: &Path,
) -> Result<(), anyhow::Error> {
    let path = unit_dir.join(ROLLBACK_UNIT);
    if std::fs::read_to_string(&path).ok().as_deref() == Some(rollback_unit_content()) {
        return Ok(());
    }
    std::fs::write(&path, rollback_unit_content())
        .with_context(|| format!("write {}", path.display()))?;
    systemd.reload().await?;
    info!("Wrote {}", path.display());
    Ok(())
}
