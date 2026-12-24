//! Applies a database's pending migrations, the way scripts/migrate.sh did: every migration file
//! numbered above the highest `migration_seq` in its `migration` table, in order. Each migration
//! adds one row to that table, so the count is also the number of the last one applied.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use ant_library::secret::format::Text;
use ant_library::services::host_address;
use anthill_manifest::{AnthillArchetype, AnthillManifest};
use anyhow::Context;
use flate2::read::GzDecoder;
use tar::Archive;
use tokio_postgres::{error::SqlState, Client, NoTls};
use tracing::{info, warn};

use crate::{
    event_loop::{replicate::artifact_manifest, routes::hosts_running},
    fs::artifact_persist_dir,
    secrets::{SecretId, SecretStore},
    state::AntZookeeperState,
};

/// Every database's monitoring user's password, which its shell migrations set.
const MONITORING_PASSWORD_SECRET: &str = "ant_db_monitoring_password";

/// A database to migrate, and the secrets its shell migrations are given.
#[derive(Debug, Clone)]
pub struct MigrationTarget {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    /// The monitoring user's password, which shell migrations set, when the environment has one.
    pub monitoring_password: Option<String>,
}

/// The database runs from a container its host deployment just restarted, it can take a moment.
const CONNECT_ATTEMPTS: u32 = 30;
const CONNECT_DELAY: Duration = Duration::from_secs(2);

pub(crate) async fn connect(target: &MigrationTarget) -> Result<Client, anyhow::Error> {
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

/// How many migrations the database has applied, N, after checking that its records say so:
/// numbered 1..N, and the next one recorded given N + 1. Any other numbering would make "the files
/// above N" the wrong ones, like beta's when a failed insert had spent a value of the sequence: its
/// 044 was recorded as 49, and every deploy after found nothing above 49 to apply. 0 when the
/// database has no migrations yet.
async fn applied(client: &Client) -> Result<i64, anyhow::Error> {
    let row = match client
        .query_one(
            "select count(*)::bigint,
                    count(distinct migration_seq)::bigint,
                    coalesce(min(migration_seq), 1)::bigint,
                    coalesce(max(migration_seq), 0)::bigint
             from migration",
            &[],
        )
        .await
    {
        Ok(row) => row,
        Err(e) if e.code() == Some(&SqlState::UNDEFINED_TABLE) => return Ok(0),
        Err(e) => return Err(e).context("read the applied migrations"),
    };
    let (count, distinct, min, max): (i64, i64, i64, i64) =
        (row.get(0), row.get(1), row.get(2), row.get(3));
    if distinct != count || min != 1 || max != count {
        let out_of_place: Vec<i32> = client
            .query(
                "select migration_seq from migration
                 where migration_seq < 1 or migration_seq > $1::bigint
                    or migration_seq in (
                      select migration_seq from migration
                      group by migration_seq having count(*) > 1
                    )
                 order by migration_seq",
                &[&count],
            )
            .await
            .context("read the migrations out of place")?
            .iter()
            .map(|r| r.get(0))
            .collect();
        anyhow::bail!(
            "the {count} migrations applied aren't numbered 1..{count}: {out_of_place:?} are out of \
             place. Renumber them to the files they are, in table migration"
        );
    }

    // The sequence's next value, as nextval would give it, without spending one.
    let next: i64 = client
        .query_one(
            "select case when is_called then last_value + 1 else last_value end
             from migration_migration_seq_seq",
            &[],
        )
        .await
        .context("read migration's sequence")?
        .get(0);
    if next != count + 1 {
        anyhow::bail!(
            "migration's sequence would record the next migration as {next}, not {}: \
             select setval('migration_migration_seq_seq', {count})",
            count + 1
        );
    }

    Ok(count)
}

/// A migration's number, from its file name: 044_reset.sh and 004-make.sql are 44 and 4.
fn number(name: &str) -> Option<i64> {
    name.split(['_', '-']).next()?.parse().ok()
}

/// Apply `migrations`' files numbered above the N applied, in order, and return their names. They
/// must be numbered N + 1 on without a gap, and leave the database recorded 1..M, M the last one's
/// number. The first that fails stops the rest.
pub async fn apply_pending(
    target: &MigrationTarget,
    migrations: &Path,
) -> Result<Vec<String>, anyhow::Error> {
    let client = connect(target).await?;
    let applied_before = applied(&client)
        .await
        .with_context(|| format!("{}'s migrations", target.database))?;
    info!("{}: {applied_before} migrations applied", target.database);

    let mut files: Vec<(i64, String, PathBuf)> = std::fs::read_dir(migrations)
        .with_context(|| format!("read {}", migrations.display()))?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            number(&name).map(|n| (n, name, e.path()))
        })
        .filter(|(n, _, _)| *n > applied_before)
        .collect();
    files.sort();

    for (expected, (n, name, _)) in (applied_before + 1..).zip(&files) {
        if *n != expected {
            anyhow::bail!(
                "{name} would be applied as migration {expected}: the migrations after \
                 {applied_before} aren't numbered {applied_before} + 1 on without a gap"
            );
        }
    }

    let mut applied_files = vec![];
    for (_, name, path) in &files {
        info!("Applying migration {name}");
        apply_file(&client, target, path).await?;
        applied_files.push(name.clone());
    }

    if let Some((last, name, _)) = files.last() {
        let applied_after = applied(&client)
            .await
            .with_context(|| format!("{}'s migrations, after {name}", target.database))?;
        if applied_after != *last {
            anyhow::bail!(
                "{}: applying through {name} left {applied_after} migrations recorded, not {last}: \
                 each migration records itself in table migration",
                target.database
            );
        }
    }

    Ok(applied_files)
}

/// Apply one file to the database, the way a migration is applied, like a scenario of data to
/// look at in dev.
pub async fn apply_one(target: &MigrationTarget, path: &Path) -> Result<(), anyhow::Error> {
    let client = connect(target).await?;
    apply_file(&client, target, path).await
}

/// Run a .sql file on the connection, or a .sh file with the database's secrets.
async fn apply_file(
    client: &Client,
    target: &MigrationTarget,
    path: &Path,
) -> Result<(), anyhow::Error> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match path.extension().and_then(|e| e.to_str()) {
        Some("sql") => {
            let sql = std::fs::read_to_string(path)?;
            client
                .batch_execute(&sql)
                .await
                .with_context(|| format!("{name}"))?;
        }
        Some("sh") => run_shell(target, path)
            .await
            .with_context(|| format!("{name}"))?,
        _ => anyhow::bail!("{name} is neither .sql nor .sh"),
    }
    Ok(())
}

/// Shell migrations take the secret files, host and port as arguments and the password in
/// PGPASSWORD, as scripts/migrate.sh ran them. The files are written to a directory only this
/// user can read, deleted when the migration ends, since secrets are otherwise only on disk
/// encrypted.
async fn run_shell(target: &MigrationTarget, path: &Path) -> Result<(), anyhow::Error> {
    let files = tempfile::tempdir()?;
    let file = |name: &str, value: Option<&str>| -> Result<PathBuf, anyhow::Error> {
        let path = files.path().join(ant_library::secret::file_name(name));
        if let Some(value) = value {
            std::fs::write(&path, value)?;
        }
        Ok(path)
    };
    let user_file = file("user", Some(&target.user))?;
    let database_file = file("database", Some(&target.database))?;
    let monitoring_password_file = file(
        MONITORING_PASSWORD_SECRET,
        target.monitoring_password.as_deref(),
    )?;

    let output = tokio::process::Command::new("bash")
        .arg(path)
        .arg(&user_file)
        .arg(&database_file)
        .arg(&monitoring_password_file)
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

/// A secret of a database on `host`, chosen like the secret push chooses it.
fn secret_id<'a>(
    manifest: &AnthillManifest,
    environment: &'a str,
    host: &'a str,
    name: &'a str,
) -> SecretId<'a> {
    let host_specific = manifest
        .secrets
        .iter()
        .any(|s| s.name == name && s.host_specific);
    SecretId::new(environment, name, host_specific.then_some(host))
}

/// The database `manifest` describes, in `environment` on `host`, with the secrets its own
/// container gets.
pub(crate) fn migration_target(
    secrets: &SecretStore,
    manifest: &AnthillManifest,
    environment: &str,
    host: &str,
) -> Result<MigrationTarget, anyhow::Error> {
    postgres_target(manifest, &host_address(host), |name| {
        let id = secret_id(manifest, environment, host, name);
        if !secrets.exists(id)? {
            return Ok(None);
        }
        Ok(Some(secrets.load(id)?.parse::<Text>()?.0))
    })
}

/// The database `manifest` describes, at `host` and its manifest's primary port, with each secret
/// as `secret` reads it, None for one that doesn't exist.
pub fn postgres_target(
    manifest: &AnthillManifest,
    host: &str,
    secret: impl Fn(&str) -> Result<Option<String>, anyhow::Error>,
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
    let optional = |name: &str| -> Result<Option<String>, anyhow::Error> {
        Ok(secret(name)?.map(|value| value.trim_end().to_string()))
    };
    let read = |name: &str| -> Result<String, anyhow::Error> {
        optional(name)?.with_context(|| format!("no secret {name}"))
    };

    Ok(MigrationTarget {
        host: host.to_string(),
        port,
        user: read(username_secret_name)?,
        database: read(database_secret_name)?,
        password: read(password_secret_name)?,
        monitoring_password: optional(MONITORING_PASSWORD_SECRET)?,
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
    let hosts = hosts_running(state, project, environment)?;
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

    let target = {
        let (secrets, environment, host) = (
            state.secrets.clone(),
            environment.to_string(),
            host.to_string(),
        );
        tokio::task::spawn_blocking(move || {
            migration_target(&secrets, &manifest, &environment, &host)
        })
        .await??
    };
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
    use crate::secrets::{memory::store_with_identity, SecretId};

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

    /// The same secrets the database's own container loads, a host-specific secret from its
    /// host's.
    #[test]
    fn migration_target_reads_the_environments_secrets() {
        let root = TempDir::new().unwrap();
        let secrets = store_with_identity(root.path());
        secrets
            .write(SecretId::new("prod", "ant_data_farm_user", None), b"ants\n")
            .unwrap();
        secrets
            .write(
                SecretId::new("prod", "ant_data_farm_db", None),
                b"typesofants",
            )
            .unwrap();
        secrets
            .write(
                SecretId::new("prod", "ant_data_farm_password", Some("antworker006")),
                b"hunter2",
            )
            .unwrap();
        secrets
            .write(
                SecretId::new("prod", "ant_db_monitoring_password", None),
                b"watching",
            )
            .unwrap();
        let manifest = manifest();

        let target = migration_target(&secrets, &manifest, "prod", "antworker006").unwrap();

        assert_eq!(target.host, "antworker006.hosts.typesofants.org");
        assert_eq!(target.port, 7000);
        assert_eq!(target.user, "ants");
        assert_eq!(target.database, "typesofants");
        assert_eq!(target.password, "hunter2");
        assert_eq!(target.monitoring_password.as_deref(), Some("watching"));
    }

    /// Only shell migrations use the monitoring password, a database without one still migrates.
    #[test]
    fn migration_target_without_a_monitoring_password() {
        let root = TempDir::new().unwrap();
        let secrets = store_with_identity(root.path());
        for name in ["ant_data_farm_user", "ant_data_farm_db"] {
            secrets
                .write(SecretId::new("prod", name, None), b"x")
                .unwrap();
        }
        secrets
            .write(
                SecretId::new("prod", "ant_data_farm_password", Some("antworker006")),
                b"hunter2",
            )
            .unwrap();

        let target = migration_target(&secrets, &manifest(), "prod", "antworker006").unwrap();

        assert_eq!(target.monitoring_password, None);
    }

    fn manifest() -> AnthillManifest {
        serde_json::from_str(
            r#"{
              "project": "ant-data-farm",
              "build": "docker",
              "archetype": { "postgres": {
                "database_secret_name": "ant_data_farm_db",
                "username_secret_name": "ant_data_farm_user",
                "password_secret_name": "ant_data_farm_password",
                "monitoring_database": "typesofants"
              } },
              "ports": { "primary": 7000 },
              "secrets": [
                { "name": "ant_data_farm_db", "format": "text" },
                { "name": "ant_data_farm_user", "format": "text" },
                { "name": "ant_data_farm_password", "host_specific": true, "format": "text" },
                { "name": "ant_db_monitoring_password", "format": "text" }
              ]
            }"#,
        )
        .unwrap()
    }
}
