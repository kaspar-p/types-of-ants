use std::path::Path;

use anyhow::Context;
use tracing::{info, instrument};

use crate::systemd::Systemd;

/// The systemd slice every typesofants service runs in. Units in it are the ones ant-host-agent
/// manages: it puts them there when writing their unit file, and finds them there on startup.
pub const SLICE_NAME: &str = "typesofants.slice";

fn slice_content() -> &'static str {
    "[Unit]
Description=All typesofants services

[Slice]

[Install]
WantedBy=multi-user.target
"
}

/// On startup, ensure [`SLICE_NAME`] exists, for all other projects to use. Its unit file is
/// written, linked and read every time: a running slice doesn't mean its file is still there, and
/// once a reload finds it gone, systemd starts no service in the slice.
#[instrument(skip(systemd))]
pub async fn ensure_slice(
    systemd: &dyn Systemd,
    archive_root_dir: &Path,
) -> Result<(), anyhow::Error> {
    let slices_dir = archive_root_dir.join("slices");
    tokio::fs::create_dir_all(&slices_dir)
        .await
        .context("creating slices dir")?;
    let slice_path = slices_dir.join(SLICE_NAME);
    tokio::fs::write(&slice_path, slice_content())
        .await
        .context("write slice content")?;

    systemd.enable_unit_file(&slice_path).await?;
    // systemd keeps what it read of a unit, a missing file too, until it reads them again.
    systemd.reload().await?;

    // Restarting a running slice would stop every service in it, this agent too.
    if systemd.is_active(SLICE_NAME).await? {
        info!("Found existing slice {SLICE_NAME}");
    } else {
        systemd.restart_unit(SLICE_NAME).await??;
        info!("Started {SLICE_NAME}");
    }

    Ok(())
}
