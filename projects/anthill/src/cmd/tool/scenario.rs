//! Dev databases' scenarios: `projects/<project>/scenarios/<name>.sql`, data in one state to
//! look at a page in, applied after dev's pending migrations. Applying one again puts its data
//! back. Only ever dev.

use std::path::{Path, PathBuf};

use ant_library::secret::{format::Text, load_secret_in, SecretError};
use ant_zookeeper::event_loop::migrate::{
    apply_one, apply_pending, postgres_target, MigrationTarget,
};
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
    let target = dev_target(&root, project)?;

    let applied = apply_pending(&target, &migration_dir(&dir)?).await?;
    info!("Applied dev's pending migrations: {applied:?}");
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

/// `project`'s dev database: its host and port from secrets/dev/build.cfg, as `ah dev` runs it,
/// and its secrets from secrets/dev.
fn dev_target(root: &Path, project: &str) -> Result<MigrationTarget, anyhow::Error> {
    let secrets = root.join("secrets").join("dev");
    let env = ant_library::env::env_vars_to_map(&secrets.join("build.cfg"))
        .context("failed to read secrets/dev/build.cfg")?;
    let manifest =
        AnthillManifest::from_file(&root.join("projects").join(project).join("anthill.json"))?
            .with_ports_from(project, &env);
    let host_var = format!("{}_HOST", project.to_uppercase().replace('-', "_"));
    let host = env
        .get(&host_var)
        .with_context(|| format!("secrets/dev/build.cfg sets no {host_var}"))?;

    postgres_target(&manifest, host, |name| {
        match load_secret_in(&secrets, name) {
            Ok(secret) => Ok(Some(secret.parse::<Text>()?.0)),
            Err(SecretError::SecretNotFound { .. }) => Ok(None),
            Err(e) => Err(e.into()),
        }
    })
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

        assert_eq!(err.to_string(), "no scenario c, there are: a, b");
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
