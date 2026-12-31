//! Applies a database's pending migrations, the way scripts/migrate.sh did: every .sql file
//! numbered above the highest `migration_seq` in its `migration` table, in order. Each migration
//! adds one row to that table, so the count is also the number of the last one applied.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use ant_library::sd::Role;
use ant_library::{
    db::{DATABASE, OWNER},
    identity,
    tls::{Files, PostgresClient},
};
use anthill_manifest::AnthillArchetype;
use anyhow::Context;
use flate2::read::GzDecoder;
use tar::Archive;
use tokio_postgres::{config::SslMode, error::SqlState, Client, NoTls};
use tracing::{info, warn};

use crate::{
    event_loop::{replicate::artifact_manifest, roles},
    fs::artifact_persist_dir,
    state::AntZookeeperState,
};

/// A database to migrate, as its owner, whom migrations run as.
#[derive(Debug, Clone)]
pub struct MigrationTarget {
    pub host: String,
    pub port: u16,
    pub database: String,
    /// How it's reached over TLS: a fleet's database, logged in to as ant-zookeeper's identity,
    /// acting as the owner. None for a local one, a test's or dev's, logged in to as the owner
    /// without a password.
    pub tls: Option<TargetTls>,
}

impl MigrationTarget {
    /// The database at `host` and `port`, a test's or dev's, which has no identity.
    pub fn local(host: &str, port: u16) -> Self {
        Self {
            host: host.to_string(),
            port,
            database: DATABASE.to_string(),
            tls: None,
        }
    }
}

/// A database reached over TLS: the identity presented, and the name the database's certificate
/// must carry, `service.<project>.<role>`.
#[derive(Debug, Clone)]
pub struct TargetTls {
    pub files: Files,
    pub name: String,
}

/// `host` as an IP: as it is, or the first its name resolves to.
pub(crate) async fn address(host: &str, port: u16) -> Result<std::net::IpAddr, anyhow::Error> {
    if let Ok(ip) = host.parse() {
        return Ok(ip);
    }
    tokio::net::lookup_host((host, port))
        .await?
        .next()
        .map(|address| address.ip())
        .with_context(|| format!("{host} resolves to nothing"))
}

/// The database runs from a container its host deployment just restarted, it can take a moment.
const CONNECT_ATTEMPTS: u32 = 30;
const CONNECT_DELAY: Duration = Duration::from_secs(2);

/// A session with a database to migrate, used as its `Client`.
pub struct Connection {
    client: Client,
    /// Ends once the session has, reporting how it ended.
    ended: tokio::task::JoinHandle<()>,
}

impl std::ops::Deref for Connection {
    type Target = Client;

    fn deref(&self) -> &Client {
        &self.client
    }
}

impl Connection {
    /// Ends the session and waits until it has: a database stopped right after, like `ah build`'s
    /// throwaway one, would otherwise break the session still closing.
    pub async fn close(self) {
        drop(self.client);
        let _ = self.ended.await;
    }
}

pub async fn connect(target: &MigrationTarget) -> Result<Connection, anyhow::Error> {
    let mut config = tokio_postgres::Config::new();
    config.port(target.port).dbname(&target.database);
    match &target.tls {
        None => {
            config.host(&target.host).user(OWNER);
        }
        // The certificate is checked against `host`, the database's name; `hostaddr` is where it
        // is. Config::host adds a host, so it's set once.
        Some(tls) => {
            config
                .host(&tls.name)
                .hostaddr(address(&target.host, target.port).await?)
                .user(&tls.files.name()?)
                .ssl_mode(SslMode::Require);
        }
    }
    let client_tls = target
        .tls
        .as_ref()
        .map(|tls| PostgresClient::new(tls.files.clone()));

    let mut attempt = 1;
    loop {
        let connected = match &client_tls {
            None => config
                .connect(NoTls)
                .await
                .map(|(client, connection)| (client, tokio::spawn(connection))),
            Some(client_tls) => config
                .connect(client_tls.connector()?)
                .await
                .map(|(client, connection)| (client, tokio::spawn(connection))),
        };
        match connected {
            Ok((client, connection)) => {
                let ended = tokio::spawn(async move {
                    if let Ok(Err(e)) = connection.await {
                        warn!(
                            "ANT-ERR-167: migration connection: {}",
                            ant_library::errors::chain(&e)
                        );
                    }
                });
                if target.tls.is_some() {
                    act_as_owner(&client).await?;
                }
                return Ok(Connection { client, ended });
            }
            Err(e) if attempt < CONNECT_ATTEMPTS => {
                info!(
                    "{}:{} not accepting connections yet ({}), attempt {attempt}/{CONNECT_ATTEMPTS}",
                    target.host,
                    target.port,
                    ant_library::errors::chain(&e)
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

/// Has ant-zookeeper's role, which the hand made a member of the owner, act as the database's
/// owner for the rest of the session, so what a migration makes is the owner's, as it always was.
/// The owner is the database's own, whatever its name: one made before every owner was postgres
/// keeps its own until its entrypoint renames it.
async fn act_as_owner(client: &Client) -> Result<(), anyhow::Error> {
    let owner: String = client
        .query_one(
            "select pg_get_userbyid(datdba)::text from pg_database where datname = current_database()",
            &[],
        )
        .await
        .context("read the database's owner")?
        .get(0);
    client
        .batch_execute(&format!("set role \"{}\"", owner.replace('"', "\"\"")))
        .await
        .with_context(|| format!("act as the owner, {owner}"))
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

/// Held by whoever is migrating a database, so another migrating it at once waits and then finds
/// those migrations applied: `ah dev` of a database and of a project waiting on it both migrate.
const MIGRATING_LOCK: i64 = 0x6d69_6772_6174_65;

/// Apply `migrations`' files numbered above the N applied, in order, and return their names. They
/// must be numbered N + 1 on without a gap, and leave the database recorded 1..M, M the last one's
/// number. The first that fails stops the rest.
pub async fn apply_pending(
    target: &MigrationTarget,
    migrations: &Path,
) -> Result<Vec<String>, anyhow::Error> {
    let client = connect(target).await?;
    // Released with the session, which ends with this function.
    client
        .execute("select pg_advisory_lock($1)", &[&MIGRATING_LOCK])
        .await
        .context("wait for anyone else migrating")?;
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
        apply_file(&client, path).await?;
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

    client.close().await;
    Ok(applied_files)
}

/// Apply one file to the database, the way a migration is applied, like a scenario of data to
/// look at in dev.
pub async fn apply_one(target: &MigrationTarget, path: &Path) -> Result<(), anyhow::Error> {
    let client = connect(target).await?;
    apply_file(&client, path).await
}

/// Run a .sql file on the connection.
async fn apply_file(client: &Client, path: &Path) -> Result<(), anyhow::Error> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    anyhow::ensure!(
        path.extension().and_then(|e| e.to_str()) == Some("sql"),
        "{name} isn't .sql"
    );
    let sql = std::fs::read_to_string(path)?;
    client
        .batch_execute(&sql)
        .await
        .with_context(|| format!("{name}"))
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

/// Every postgres database registered in `environment`'s role in Consul, by project, each reached
/// over TLS as the database it is in its environment.
pub(crate) async fn databases(
    state: &AntZookeeperState,
    environment: &str,
) -> Result<Vec<(String, MigrationTarget)>, anyhow::Error> {
    let registered = state.consul.databases(environment.parse::<Role>()?).await?;
    Ok(registered
        .into_iter()
        .map(|d| {
            let target = MigrationTarget {
                tls: Some(TargetTls {
                    files: state.identity.clone(),
                    name: identity::service_name(&d.project, environment),
                }),
                ..MigrationTarget::local(&d.address, d.port)
            };
            (d.project, target)
        })
        .collect())
}

/// The database_migration step: apply what the revision's migrations add to the environment's
/// database, which its host step just deployed.
pub(crate) async fn migrate_step(
    state: &AntZookeeperState,
    revision: &str,
    project: &str,
    environment: &str,
) -> Result<(), anyhow::Error> {
    let artifact = revision_artifact(state, revision, project).await?;
    let manifest = {
        let artifact = artifact.clone();
        tokio::task::spawn_blocking(move || artifact_manifest(&artifact)).await??
    };
    let Some(AnthillArchetype::Postgres { migration_dir, .. }) = &manifest.archetype else {
        anyhow::bail!("{project} isn't a postgres database");
    };
    let callers = manifest
        .tls
        .as_ref()
        .map(|tls| tls.callers.clone())
        .unwrap_or_default();

    let migrations = tempfile::tempdir()?;
    {
        let (artifact, dir, dest) = (
            artifact.clone(),
            migration_dir.clone(),
            migrations.path().to_path_buf(),
        );
        tokio::task::spawn_blocking(move || extract_migrations(&artifact, &dir, &dest)).await??;
    }

    let (_, target) = databases(state, environment)
        .await?
        .into_iter()
        .find(|(p, _)| p == project)
        .with_context(|| {
            format!("{project} isn't a postgres database registered in Consul in {environment}")
        })?;
    let applied = apply_pending(&target, migrations.path()).await?;
    info!("Migrated {project} in {environment}: {applied:?}");

    let roles = roles::caller_roles(&callers, environment)?;
    let client = connect(&target).await?;
    roles::keep(&client, &roles).await?;
    client.close().await;
    info!("{project} in {environment} lets in {roles:?}");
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

    use flate2::{write::GzEncoder, Compression};
    use tempfile::TempDir;

    use super::extract_migrations;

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
        add(&format!("./{dir}/002_ant.sql"), "select 2;");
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

        assert_eq!(names(out.path()), vec!["001_bootstrap.sql", "002_ant.sql"]);
    }

    #[test]
    fn extract_migrations_reads_the_declared_directory() {
        let (root, out) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let artifact = build(root.path(), "db/migrations");

        extract_migrations(&artifact, "db/migrations", out.path()).unwrap();

        assert_eq!(names(out.path()), vec!["001_bootstrap.sql", "002_ant.sql"]);
    }
}
