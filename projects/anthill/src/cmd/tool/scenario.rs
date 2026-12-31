//! Dev databases' scenarios: `projects/<project>/scenarios/<name>.sql`, data in one state to
//! look at a page in, applied after dev's pending migrations. Applying one again puts its data
//! back. Only ever dev.

use std::path::{Path, PathBuf};

use ant_zookeeper::event_loop::migrate::{apply_one, apply_pending, MigrationTarget};
use anthill_manifest::{AnthillArchetype, AnthillManifest};
use anyhow::Context;
use tracing::info;

use crate::git::GitState;

/// Applies dev's pending migrations to `project`'s dev database, the one `ah dev <project>` runs,
/// then its scenario `name`.
pub async fn apply_scenario(project: &str, name: &str) -> Result<(), anyhow::Error> {
    let root = GitState::new().context("failed to find git root")?.root;
    let dir = root.join("projects").join(project);
    let scenario = scenario_path(&dir.join("scenarios"), name)?;
    let target = dev_target(&dir)?;

    migrate_dev(&dir).await?;
    apply_one(&target, &scenario).await?;
    info!("Applied scenario {name}, see {}", scenario.display());
    Ok(())
}

/// The scenario `name` in `scenarios`, or an error listing the ones there are.
pub(crate) fn scenario_path(scenarios: &Path, name: &str) -> Result<PathBuf, anyhow::Error> {
    let path = scenarios.join(format!("{name}.sql"));
    if path.is_file() {
        return Ok(path);
    }
    let mut names: Vec<String> = std::fs::read_dir(scenarios)
        .with_context(|| format!("read {}", scenarios.display()))?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            e.file_name()
                .to_string_lossy()
                .strip_suffix(".sql")
                .map(str::to_string)
        })
        .collect();
    names.sort();
    anyhow::bail!("no scenario {name}, there are: {}", names.join(", "))
}

/// The directory of `project`'s migrations, as its anthill.json names it.
pub(crate) fn migration_dir(project: &Path) -> Result<PathBuf, anyhow::Error> {
    let manifest = AnthillManifest::from_file(&project.join("anthill.json"))?;
    let Some(AnthillArchetype::Postgres { migration_dir, .. }) = &manifest.archetype else {
        anyhow::bail!("{} isn't a postgres database", project.display());
    };
    Ok(project.join(migration_dir))
}

/// The project at `project`'s dev database, the one `ah dev` runs on its primary port. Its image
/// has no migrations: a new one is empty until they're applied.
fn dev_target(project: &Path) -> Result<MigrationTarget, anyhow::Error> {
    let manifest = AnthillManifest::from_file(&project.join("anthill.json"))?;
    let port = manifest
        .ports
        .and_then(|p| p.primary)
        .with_context(|| format!("{} has no primary port", project.display()))?;
    Ok(MigrationTarget::local("localhost", port))
}

/// Applies the project at `project`'s pending migrations to its dev database, waiting for anyone
/// else applying them, and returns once it has every one.
pub(crate) async fn migrate_dev(project: &Path) -> Result<(), anyhow::Error> {
    let applied = apply_pending(&dev_target(project)?, &migration_dir(project)?).await?;
    info!(
        "Applied {}'s pending migrations: {applied:?}",
        project.display()
    );
    Ok(())
}

#[cfg(test)]
mod test {
    use tempfile::TempDir;

    use super::scenario_path;

    #[test]
    fn scenario_path_lists_the_scenarios_for_an_unknown_name() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("b.sql"), "").unwrap();
        std::fs::write(dir.path().join("a.sql"), "").unwrap();

        let err = scenario_path(dir.path(), "c").unwrap_err();

        assert_eq!(format!("{err:#}"), "no scenario c, there are: a, b");
    }

    #[test]
    fn scenario_path_finds_a_scenario() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("a.sql"), "").unwrap();

        assert_eq!(
            scenario_path(dir.path(), "a").unwrap(),
            dir.path().join("a.sql")
        );
    }
}
