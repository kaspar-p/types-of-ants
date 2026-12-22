//! Applies a database's pending migrations, the way scripts/migrate.sh did: every migration file
//! numbered above the highest `migration_seq` in its `migration` table, in order. Each migration
//! adds one row to that table, so the count is also the number of the last one applied.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use ant_library::services::host_address;
use anthill_manifest::{AnthillArchetype, AnthillManifest};
use anyhow::Context;
use flate2::read::GzDecoder;
use tar::Archive;
use tokio_postgres::{error::SqlState, Client, NoTls};
use tracing::{info, warn};

use crate::{
    event_loop::{replicate::artifact_manifest, routes::hosts_running},
    fs::{artifact_persist_dir, host_specific_secret_file_path, secret_file_path},
    state::AntZookeeperState,
};

/// Every database's monitoring user's password, which its shell migrations set.
const MONITORING_PASSWORD_SECRET: &str = "ant_db_monitoring_password";

/// A database to migrate, and the secret files its shell migrations are given.
#[derive(Debug, Clone)]
pub struct MigrationTarget {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    pub user_file: PathBuf,
    pub database_file: PathBuf,
    pub monitoring_password_file: PathBuf,
}

/// The database runs from a container its host deployment just restarted, it can take a moment.
const CONNECT_ATTEMPTS: u32 = 30;
const CONNECT_DELAY: Duration = Duration::from_secs(2);

async fn connect(target: &MigrationTarget) -> Result<Client, anyhow::Error> {
    let mut config = tokio_postgres::Config::new();
    config
        .host(&target.host)
        .port(target.port)
        .user(&target.user)
        .password(&target.password)
        .dbname(&target.database);

    let mut attempt = 1;
    loop {
        match config.connect(NoTls).await {
            Ok((client, connection)) => {
                tokio::spawn(async move {
                    if let Err(e) = connection.await {
                        warn!(
                            "ANT-ERR-167: migration connection: {}",
                            ant_library::errors::chain(&e)
                        );
                    }
                });
                return Ok(client);
            }
            Err(e) if attempt < CONNECT_ATTEMPTS => {
                info!(
                    "{}:{} not accepting connections yet ({e}), attempt {attempt}/{CONNECT_ATTEMPTS}",
                    target.host, target.port
                );
                attempt += 1;
                tokio::time::sleep(CONNECT_DELAY).await;
            }
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("connect to {}:{}", target.host, target.port))
            }
        }
    }
}

/// The number of the last migration applied, 0 when the database has none yet.
async fn highest_applied(client: &Client) -> Result<i64, anyhow::Error> {
    match client
        .query_one(
            "select coalesce(max(migration_seq), 0)::bigint from migration",
            &[],
        )
        .await
    {
        Ok(row) => Ok(row.get(0)),
        Err(e) if e.code() == Some(&SqlState::UNDEFINED_TABLE) => Ok(0),
        Err(e) => Err(e).context("read the highest applied migration"),
    }
}

/// A migration's number, from its file name: 044_reset.sh and 004-make.sql are 44 and 4.
fn number(name: &str) -> Option<i64> {
    name.split(['_', '-']).next()?.parse().ok()
}

/// Apply `migrations`' files numbered above the highest applied, in order, and return their names.
/// The first that fails stops the rest.
pub async fn apply_pending(
    target: &MigrationTarget,
    migrations: &Path,
) -> Result<Vec<String>, anyhow::Error> {
    let client = connect(target).await?;
    let highest = highest_applied(&client).await?;
    info!("{}: highest applied migration {highest}", target.database);

    let mut files: Vec<(i64, String, PathBuf)> = std::fs::read_dir(migrations)
        .with_context(|| format!("read {}", migrations.display()))?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            number(&name).map(|n| (n, name, e.path()))
        })
        .filter(|(n, _, _)| *n > highest)
        .collect();
    files.sort();

    let mut applied = vec![];
    for (_, name, path) in files {
        info!("Applying migration {name}");
        match path.extension().and_then(|e| e.to_str()) {
            Some("sql") => {
                let sql = std::fs::read_to_string(&path)?;
                client
                    .batch_execute(&sql)
                    .await
                    .with_context(|| format!("migration {name}"))?;
            }
            Some("sh") => run_shell(target, &path)
                .await
                .with_context(|| format!("migration {name}"))?,
            _ => anyhow::bail!("migration {name} is neither .sql nor .sh"),
        }
        applied.push(name);
    }

    Ok(applied)
}

/// Shell migrations take the secret files, host and port as arguments and the password in
/// PGPASSWORD, as scripts/migrate.sh ran them.
async fn run_shell(target: &MigrationTarget, path: &Path) -> Result<(), anyhow::Error> {
    let output = tokio::process::Command::new("bash")
        .arg(path)
        .arg(&target.user_file)
        .arg(&target.database_file)
        .arg(&target.monitoring_password_file)
        .arg(&target.host)
        .arg(target.port.to_string())
        .env("PGPASSWORD", &target.password)
        .output()
        .await?;
    if !output.status.success() {
        anyhow::bail!(
            "exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// Copy the migrations at `dir` in a build's tarball into `dest`.
pub(crate) fn extract_migrations(
    artifact: &Path,
    dir: &str,
    dest: &Path,
) -> Result<(), anyhow::Error> {
    let mut archive = Archive::new(GzDecoder::new(
        std::fs::File::open(artifact).with_context(|| format!("open {}", artifact.display()))?,
    ));
    let dir = Path::new(dir.trim_start_matches("./"));
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let path = path.strip_prefix(".").unwrap_or(&path);
        let Ok(name) = path.strip_prefix(dir) else {
            continue;
        };
        if entry.header().entry_type().is_file() && name.components().count() == 1 {
            entry.unpack(dest.join(name))?;
        }
    }
    Ok(())
}

/// The file at `path` in a build's tarball, as text.
pub(crate) fn read_artifact_file(artifact: &Path, path: &str) -> Result<String, anyhow::Error> {
    let mut archive = Archive::new(GzDecoder::new(
        std::fs::File::open(artifact).with_context(|| format!("open {}", artifact.display()))?,
    ));
    let wanted = Path::new(path.trim_start_matches("./"));
    for entry in archive.entries()? {
        let mut entry = entry?;
        let entry_path = entry.path()?.into_owned();
        if entry_path.strip_prefix(".").unwrap_or(&entry_path) == wanted {
            let mut content = String::new();
            std::io::Read::read_to_string(&mut entry, &mut content)?;
            return Ok(content);
        }
    }
    anyhow::bail!("no {path} in {}", artifact.display())
}

/// A secret's file for a database on `host`, chosen like the secret push chooses it.
fn secret_path(
    root_dir: &PathBuf,
    manifest: &AnthillManifest,
    environment: &str,
    host: &str,
    name: &str,
) -> PathBuf {
    let host_specific = manifest
        .secrets
        .iter()
        .any(|s| s.name() == name && s.is_host_specific());
    if host_specific {
        host_specific_secret_file_path(root_dir, environment, name, host)
    } else {
        secret_file_path(root_dir, environment, name)
    }
}

/// The database `manifest` describes, in `environment` on `host`, with the secrets its own
/// container gets.
pub(crate) fn migration_target(
    root_dir: &PathBuf,
    manifest: &AnthillManifest,
    environment: &str,
    host: &str,
) -> Result<MigrationTarget, anyhow::Error> {
    let Some(AnthillArchetype::Postgres {
        database_secret_name,
        username_secret_name,
        password_secret_name,
        ..
    }) = &manifest.archetype
    else {
        anyhow::bail!("{} isn't a postgres database", manifest.project);
    };
    let port = manifest
        .ports
        .as_ref()
        .and_then(|p| p.primary)
        .with_context(|| format!("{} has no primary port", manifest.project))?;
    let path = |name: &str| secret_path(root_dir, manifest, environment, host, name);
    let read = |file: &PathBuf| {
        std::fs::read_to_string(file)
            .map(|s| s.trim_end().to_string())
            .with_context(|| format!("read {}", file.display()))
    };

    let user_file = path(username_secret_name);
    let database_file = path(database_secret_name);
    Ok(MigrationTarget {
        host: host_address(host),
        port,
        user: read(&user_file)?,
        database: read(&database_file)?,
        password: read(&path(password_secret_name))?,
        user_file,
        database_file,
        monitoring_password_file: path(MONITORING_PASSWORD_SECRET),
    })
}

/// The database_migration step: apply what the revision's migrations add to the environment's
/// database, which its host step just deployed.
pub(crate) async fn migrate_step(
    state: &AntZookeeperState,
    revision: &str,
    project: &str,
    environment: &str,
) -> Result<(), anyhow::Error> {
    let hosts = hosts_running(state, project, environment);
    let [host] = hosts.as_slice() else {
        anyhow::bail!("{project} runs on {hosts:?} in {environment}, a database runs on one host");
    };

    let artifact = revision_artifact(state, revision, project).await?;
    let manifest = {
        let artifact = artifact.clone();
        tokio::task::spawn_blocking(move || artifact_manifest(&artifact)).await??
    };
    let Some(AnthillArchetype::Postgres { migration_dir, .. }) = &manifest.archetype else {
        anyhow::bail!("{project} isn't a postgres database");
    };

    let migrations = tempfile::tempdir()?;
    {
        let (artifact, dir, dest) = (
            artifact.clone(),
            migration_dir.clone(),
            migrations.path().to_path_buf(),
        );
        tokio::task::spawn_blocking(move || extract_migrations(&artifact, &dir, &dest)).await??;
    }

    let target = migration_target(&state.root_dir, &manifest, environment, host)?;
    let applied = apply_pending(&target, migrations.path()).await?;
    info!("Migrated {project} in {environment}: {applied:?}");
    Ok(())
}

/// Any of the revision's builds of `project`, they all hold the same manifest and migrations.
pub(crate) async fn revision_artifact(
    state: &AntZookeeperState,
    revision: &str,
    project: &str,
) -> Result<PathBuf, anyhow::Error> {
    let arch = state
        .db
        .list_artifacts_for_revision_id(revision)
        .await?
        .into_iter()
        .find(|(_, artifact_project, ..)| artifact_project == project)
        .map(|(_, _, arch, ..)| arch)
        .with_context(|| format!("no artifact of {project} for {revision}"))?;
    let (_, _, artifact) = state
        .db
        .get_artifact_by_revision(revision, project, Some(&arch))
        .await?
        .with_context(|| format!("no {arch:?} artifact of {project} for {revision}"))?;
    Ok(artifact_persist_dir(&state.root_dir).join(artifact))
}

#[cfg(test)]
mod test {
    use std::{fs, io::Write, path::Path};

    use anthill_manifest::AnthillManifest;
    use flate2::{write::GzEncoder, Compression};
    use tempfile::TempDir;

    use super::{extract_migrations, migration_target};

    /// A build like `ah build` makes for a database: its files, and the migrations at `dir`.
    fn build(root: &Path, dir: &str) -> std::path::PathBuf {
        let path = root.join("ant-data-farm.aarch64.v1.bld");
        let mut tar = tar::Builder::new(GzEncoder::new(
            fs::File::create(&path).unwrap(),
            Compression::fast(),
        ));
        let mut add = |name: &str, body: &str| {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, name, body.as_bytes()).unwrap();
        };
        add("./anthill.json", "{}");
        add("./docker-compose.yml", "services: {}");
        add(&format!("./{dir}/001_bootstrap.sql"), "select 1;");
        add(&format!("./{dir}/002_reset.sh"), "#!/bin/bash");
        tar.into_inner().unwrap().finish().unwrap().flush().unwrap();
        path
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn extract_migrations_takes_only_the_migrations() {
        let (root, out) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let artifact = build(root.path(), "migrations");

        extract_migrations(&artifact, "migrations", out.path()).unwrap();

        assert_eq!(names(out.path()), vec!["001_bootstrap.sql", "002_reset.sh"]);
    }

    #[test]
    fn extract_migrations_reads_the_declared_directory() {
        let (root, out) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let artifact = build(root.path(), "db/migrations");

        extract_migrations(&artifact, "db/migrations", out.path()).unwrap();

        assert_eq!(names(out.path()), vec!["001_bootstrap.sql", "002_reset.sh"]);
    }

    /// The same files the database's own container loads, a host-specific secret from its host's.
    #[test]
    fn migration_target_reads_the_environments_secrets() {
        let root = TempDir::new().unwrap();
        let secrets = root.path().join("secrets-db").join("prod");
        fs::create_dir_all(secrets.join("hosts").join("antworker006")).unwrap();
        fs::write(secrets.join("ant_data_farm_user.secret"), "ants\n").unwrap();
        fs::write(secrets.join("ant_data_farm_db.secret"), "typesofants").unwrap();
        fs::write(
            secrets
                .join("hosts")
                .join("antworker006")
                .join("ant_data_farm_password.secret"),
            "hunter2",
        )
        .unwrap();
        let manifest: AnthillManifest = serde_json::from_str(
            r#"{
              "project": "ant-data-farm",
              "build": "docker",
              "archetype": { "postgres": {
                "database_secret_name": "ant_data_farm_db",
                "username_secret_name": "ant_data_farm_user",
                "password_secret_name": "ant_data_farm_password"
              } },
              "ports": { "primary": 7000 },
              "secrets": [
                "ant_data_farm_db",
                "ant_data_farm_user",
                { "name": "ant_data_farm_password", "host_specific": true },
                "ant_db_monitoring_password"
              ]
            }"#,
        )
        .unwrap();

        let target = migration_target(
            &root.path().to_path_buf(),
            &manifest,
            "prod",
            "antworker006",
        )
        .unwrap();

        assert_eq!(target.host, "antworker006.hosts.typesofants.org");
        assert_eq!(target.port, 7000);
        assert_eq!(target.user, "ants");
        assert_eq!(target.database, "typesofants");
        assert_eq!(target.password, "hunter2");
        assert_eq!(target.user_file, secrets.join("ant_data_farm_user.secret"));
        assert_eq!(
            target.monitoring_password_file,
            secrets.join("ant_db_monitoring_password.secret")
        );
    }
}
