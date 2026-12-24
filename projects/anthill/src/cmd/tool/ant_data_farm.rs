//! ant-data-farm's dev database: scenarios of data to look at a page in, like a profile with
//! each state of its emails and phone numbers.

use std::path::{Path, PathBuf};

use ant_library::secret::{load_secret_in, SecretError};
use ant_zookeeper::event_loop::migrate::{
    apply_one, apply_pending, postgres_target, MigrationTarget,
};
use anthill_manifest::{AnthillArchetype, AnthillManifest};
use anyhow::Context;
use tracing::info;

use crate::git::GitState;

const PROJECT: &str = "ant-data-farm";

/// ant-data-farm's dev database, the one `ah dev ant-data-farm` runs.
#[derive(clap::Args)]
pub struct AntDataFarmCmd {
    #[command(subcommand)]
    cmd: AntDataFarmSubcommand,
}

#[derive(clap::Subcommand)]
enum AntDataFarmSubcommand {
    /// Applies dev's pending migrations, then projects/ant-data-farm/scenarios/<name>.sql: data
    /// in one state, like users to log in as. Only ever dev.
    ApplyScenario {
        /// The scenario's file name, without .sql.
        name: String,
    },
}

pub async fn ant_data_farm(cmd: AntDataFarmCmd) -> Result<(), anyhow::Error> {
    let root = GitState::new().context("failed to find git root")?.root;
    match cmd.cmd {
        AntDataFarmSubcommand::ApplyScenario { name } => {
            let project = root.join("projects").join(PROJECT);
            let scenario = scenario_path(&project.join("scenarios"), &name)?;
            let target = dev_target(&root, PROJECT)?;

            let applied = apply_pending(&target, &migration_dir(&project)?).await?;
            info!("Applied dev's pending migrations: {applied:?}");
            apply_one(&target, &scenario).await?;
            info!("Applied scenario {name}, see {}", scenario.display());
            Ok(())
        }
    }
}

/// The scenario `name` in `scenarios`, or an error listing the ones there are.
fn scenario_path(scenarios: &Path, name: &str) -> Result<PathBuf, anyhow::Error> {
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
fn migration_dir(project: &Path) -> Result<PathBuf, anyhow::Error> {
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
            Ok(value) => Ok(Some(value)),
            Err(e) if matches!(e.downcast_ref(), Some(SecretError::SecretNotFound { .. })) => {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    })
}

#[cfg(test)]
mod test {
    use std::path::PathBuf;

    use ant_data_farm::AntDataFarmClient;
    use ant_library::db::{DatabaseConfig, TypesOfAntsDatabase};
    use ant_library_test::db::TestDatabase;
    use ant_zookeeper::event_loop::migrate::{apply_one, apply_pending, MigrationTarget};
    use tempfile::TempDir;

    use super::{migration_dir, scenario_path};

    fn project() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("ant-data-farm")
    }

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

    /// Applied to a database with every migration, twice, each user logs in with their API token
    /// and their contacts are in the states the scenario says.
    #[tokio::test]
    async fn profile_contacts_scenario_applies_again_and_logs_in() {
        let db = TestDatabase::new("ant-data-farm").await;
        let target = MigrationTarget {
            host: db.config.host.clone(),
            port: db.config.port,
            database: db.config.database_name.clone(),
            user: db.config.database_user.clone(),
            password: db.config.database_password.clone(),
            monitoring_password: Some("monitoring".to_string()),
        };
        let scenario = scenario_path(&project().join("scenarios"), "profile-contacts").unwrap();

        apply_pending(&target, &migration_dir(&project()).unwrap())
            .await
            .unwrap();
        apply_one(&target, &scenario).await.unwrap();
        apply_one(&target, &scenario).await.unwrap();

        let dao = AntDataFarmClient::connect(&DatabaseConfig {
            migration_dirs: vec![],
            ..db.config.clone()
        })
        .await
        .unwrap();

        for (user, token) in [
            ("scenarionew", "scenarionewtoken"),
            ("scenarioone", "scenariononetoken"),
            ("scenariomany", "scenariomanytoken"),
        ] {
            assert!(
                dao.api_tokens
                    .verify_token_user(user, token)
                    .await
                    .unwrap()
                    .is_some(),
                "{user} logs in with {token}"
            );
        }

        let new = dao
            .users
            .get_one_by_user_name("scenarionew")
            .await
            .unwrap()
            .unwrap();
        assert!(new.emails.is_empty() && new.phone_numbers.is_empty());

        let one = dao
            .users
            .get_one_by_user_name("scenarioone")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(one.emails, vec!["scenario-one@example.com"]);
        assert!(dao
            .verifications
            .is_email_verified(&one.user_id, "scenario-one@example.com")
            .await
            .unwrap());

        let many = dao
            .users
            .get_one_by_user_name("scenariomany")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(many.emails.len(), 2);
        assert_eq!(many.phone_numbers.len(), 2);
        let pending = dao
            .verifications
            .pending_contacts(&many.user_id)
            .await
            .unwrap();
        assert_eq!(pending.emails, vec!["scenario-many.pending@example.com"]);
        assert_eq!(pending.phone_numbers, vec!["+15555550102"]);
    }
}
