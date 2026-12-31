//! Docker Compose, which brings a Docker project's containers up to an installation's
//! docker-compose.yml: it recreates a container only when its config or its image changed, and
//! leaves the rest running.

pub mod memory;

use std::path::{Path, PathBuf};

use anyhow::Context;
use tracing::info;

#[async_trait::async_trait]
pub trait Compose: Send + Sync + std::fmt::Debug {
    /// Brings `project`'s containers up to `installation`'s docker-compose.yml, with
    /// `environment` as its unit gives it, and waits for them to be running and healthy.
    async fn up(
        &self,
        project: &str,
        installation: &Path,
        environment: &[(String, String)],
    ) -> Result<(), anyhow::Error>;
}

/// The host's docker-compose, the one every Docker project's run.sh runs.
#[derive(Debug)]
pub struct DockerCompose {
    pub bin: PathBuf,
}

#[async_trait::async_trait]
impl Compose for DockerCompose {
    async fn up(
        &self,
        project: &str,
        installation: &Path,
        environment: &[(String, String)],
    ) -> Result<(), anyhow::Error> {
        // From the installation itself, not `current`: a relative path in docker-compose.yml, like
        // a database's ./ant-db-hand, then names this version's file, so its container changes
        // with it. PWD too, which Compose takes for its directory when it names the same one.
        let installation = std::fs::canonicalize(installation)
            .with_context(|| format!("resolve {}", installation.display()))?;
        info!("Bringing {project} up to {}...", installation.display());
        let output = tokio::process::Command::new(&self.bin)
            .args([
                "--project-name",
                project,
                "up",
                "--detach",
                "--wait",
                "--no-build",
            ])
            .current_dir(&installation)
            .env("PWD", &installation)
            .envs(environment.iter().map(|(k, v)| (k, v)))
            .output()
            .await
            .with_context(|| format!("run {}", self.bin.display()))?;
        anyhow::ensure!(
            output.status.success(),
            "{} up {}: {}",
            self.bin.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(())
    }
}
