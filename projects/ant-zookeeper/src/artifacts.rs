//! The builds ant-zookeeper keeps in `artifacts-db`. A deployment reads its revision's artifact,
//! and an unwind the one it puts back, so each project keeps a few revisions and every one a
//! deployment still needs; the rest only filled the disk.

use std::{collections::HashSet, io::ErrorKind};

use tracing::info;

use crate::{fs::artifact_persist_dir, state::AntZookeeperState};

/// The newest activated revisions each project keeps beyond those a deployment still needs.
const KEPT_PER_PROJECT: i64 = 4;

/// Remove every artifact no deployment can need again, its row first, so no row names a file
/// that's gone. A file another row names stays: a version built again, like one deployed from
/// changes not yet committed, whose version is HEAD's, has its first build's file name.
pub async fn prune(state: &AntZookeeperState) -> Result<(), anyhow::Error> {
    let dir = artifact_persist_dir(&state.root_dir);
    let past = state.db.artifacts_past_retention(KEPT_PER_PROJECT).await?;
    for (artifact_id, _) in &past {
        state.db.delete_artifact(artifact_id).await?;
    }
    let named: HashSet<_> = state.db.artifact_paths().await?.into_iter().collect();
    for (artifact_id, path) in past {
        if named.contains(&path) {
            info!("Keeping [{}] for another artifact", path.display());
            continue;
        }
        let path = dir.join(path);
        info!("Removing artifact [{artifact_id}] at [{}]", path.display());
        match tokio::fs::remove_file(&path).await {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// [`prune`], then remove each file no artifact names: from before there was retention, or an
/// upload killed between writing its file and its row. Only for startup, while no upload is
/// running: an upload's file has no row yet.
pub async fn prune_at_startup(state: &AntZookeeperState) -> Result<(), anyhow::Error> {
    prune(state).await?;

    let named: HashSet<_> = state.db.artifact_paths().await?.into_iter().collect();
    let dir = artifact_persist_dir(&state.root_dir);
    let mut entries = match tokio::fs::read_dir(&dir).await {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name();
        if !named.contains(std::path::Path::new(&name)) {
            info!(
                "Removing [{}], which no artifact names",
                entry.path().display()
            );
            tokio::fs::remove_file(entry.path()).await?;
        }
    }
    Ok(())
}
