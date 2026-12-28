//! ant-archive's storage nodes: the secret each node lets its clients in with,
//! `ant_archive_storage_auth`, derived from the clients' own secrets, which hold the passwords.
//! Nodes outside the fleet, like hisbaan01 and alex01, get it from their owners, out of band. And
//! ant-archive-db's backups, which ant-backing-it-up keeps on the nodes themselves. Nodes outside
//! the fleet have no Consul agent to register them, so they're put in the catalog from their
//! `projects/ant-archive-storage/external-services` files.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use ant_backing_it_up::{
    backup_file::{self, Encoding as BackupEncoding},
    backup_key_prefix,
    storage_nodes::{Retry, StorageNodes},
    BackupStore,
};
use ant_library::{
    rng::{Rng, SystemRng},
    sd::writer::SCHEME_META,
    secret::format::{HostUserPassword, HostUserPasswords, Lines, UserHash, UserHashes},
};
use ant_zookeeper::secrets::{SecretId, SecretStore};
use anyhow::Context;
use base64ct::{Base64UrlUnpadded, Encoding};
use serde::Deserialize;

use super::{cluster::Consul, scenario::apply_scenario, zookeeper_secrets};
use crate::{cmd::curl::service_discovery, git::GitState};

#[derive(clap::Args)]
pub struct AntArchiveCmd {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Prints the node's ant_archive_storage_auth: each client's login for the node, from its
    /// secret, with the password hashed and the namespaces clients.json grants it.
    DeriveNodeAuth {
        node: String,
        #[arg(long, default_value = "prod")]
        env: String,
    },
    /// Gives a client a new password for the node, in the client's secret, keeping its user. The
    /// node lets it in once its owner installs what derive-node-auth prints next.
    RotateNodePassword {
        node: String,
        /// The client, as clients.json names it, like ant-archive.
        #[arg(long)]
        client: String,
        #[arg(long, default_value = "prod")]
        env: String,
    },
    /// Writes ant-archive-db's newest backup, or the one at --key, to stdout: SQL to restore it
    /// from, read from the storage nodes and decrypted with the Keychain's identity. It finds the
    /// nodes in Consul, through `ah dev ant-matchmaker client`.
    FetchDbBackup {
        /// A backup's key, as the log line of the backup that saved it names it.
        #[arg(long)]
        key: Option<String>,
        #[arg(long, default_value = "prod")]
        env: String,
    },
    /// Puts a node outside the fleet, like alex01, in the cluster's catalog as its
    /// external-services file describes it, through one of the servers' agents, and prints what
    /// the catalog then holds for it. Registering again replaces it, like after a change to the
    /// file.
    RegisterExternalService { node: String },
    /// Applies dev's pending migrations to ant-archive-db, then
    /// projects/ant-archive-db/scenarios/<name>.sql: storage nodes, objects and where their
    /// chunks are, for ant-archive-fe to show. Only ever dev.
    ApplyScenario {
        /// The scenario's file name, without .sql.
        name: String,
    },
}

/// The database whose backups are on the storage nodes.
const ARCHIVE_DB: &str = "ant-archive-db";

/// The client of the storage nodes that backs ant-archive-db up, as clients.json names it.
const BACKUP_CLIENT: &str = "ant-backing-it-up";

/// A client of the storage nodes, from `projects/ant-archive-storage/clients.json`: the secret
/// holding its login for each node, and the namespaces it may use there.
#[derive(Deserialize)]
pub(crate) struct Client {
    pub client: String,
    pub secret: String,
    pub namespaces: Vec<String>,
}

/// Bytes in a new password: 36 characters of URL-safe base64, which has no ':'.
const PASSWORD_BYTES: usize = 27;

pub async fn ant_archive(cmd: AntArchiveCmd) -> Result<(), anyhow::Error> {
    match cmd.action {
        Action::DeriveNodeAuth { node, env } => {
            let (clients, secrets) = (clients()?, zookeeper_secrets()?);
            let logins = clients
                .iter()
                .map(|c| Ok((c, read_logins(&secrets, &env, c)?)))
                .collect::<Result<Vec<_>, anyhow::Error>>()?;
            let pairs: Vec<_> = logins.iter().map(|(c, l)| (*c, l)).collect();
            print!("{}", derive_node_auth(&node, &pairs)?);
        }
        Action::RotateNodePassword { node, client, env } => {
            let (clients, secrets) = (clients()?, zookeeper_secrets()?);
            let client = find_client(&clients, &client)?;
            // A client's first password starts its secret.
            let logins = if secrets.exists(SecretId::new(&env, &client.secret, None))? {
                read_logins(&secrets, &env, client)?
            } else {
                Lines(vec![])
            };
            let mut bytes = [0u8; PASSWORD_BYTES];
            SystemRng.fill(&mut bytes);
            let password = Base64UrlUnpadded::encode_string(&bytes);
            let rotated = with_password(&logins, &node, &client.client, &password);
            let path = secrets.write(
                SecretId::new(&env, &client.secret, None),
                rotated.to_string().as_bytes(),
            )?;
            eprintln!(
                "Wrote {}'s new password for {node} to {}: send its owner `ah tool ant-archive \
                 derive-node-auth {node}`, then deploy {}.",
                client.client,
                path.display(),
                client.client
            );
        }
        Action::FetchDbBackup { key, env } => {
            let (clients, secrets) = (clients()?, zookeeper_secrets()?);
            let client = find_client(&clients, BACKUP_CLIENT)?;
            fetch_db_backup(&secrets, &env, client, key).await?;
        }
        Action::RegisterExternalService { node } => {
            register_external_service(&node).await?;
        }
        Action::ApplyScenario { name } => {
            apply_scenario(ARCHIVE_DB, &name).await?;
        }
    }
    Ok(())
}

/// Where each node outside the fleet's catalog registration is, as `<node>.json`.
pub(crate) fn external_services_dir() -> Result<PathBuf, anyhow::Error> {
    Ok(GitState::new()
        .context("failed to find git root")?
        .root
        .join("projects/ant-archive-storage/external-services"))
}

/// The node's catalog registration, from `<node>.json` in `dir`. Its `Node` is the node's name in
/// the ring that places backups, and ant-backing-it-up refuses a node without a scheme, so a file
/// that gets either wrong is refused here, before it's in the catalog.
pub(crate) fn external_registration(
    dir: &Path,
    node: &str,
) -> Result<serde_json::Value, anyhow::Error> {
    let path = dir.join(format!("{node}.json"));
    if !path.exists() {
        let mut nodes: Vec<String> = std::fs::read_dir(dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .filter_map(|e| {
                e.ok()?
                    .path()
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
            })
            .collect();
        nodes.sort();
        anyhow::bail!(
            "no {}: only {} have files",
            path.display(),
            nodes.join(", ")
        );
    }
    let file = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let registration: serde_json::Value =
        serde_json::from_slice(&file).with_context(|| format!("parsing {}", path.display()))?;
    let named = registration["Node"].as_str().unwrap_or_default();
    anyhow::ensure!(
        named == node,
        "{} registers Node {named:?}, not {node:?}",
        path.display()
    );
    anyhow::ensure!(
        registration["Service"]["Meta"][SCHEME_META].is_string(),
        "{} has no Service.Meta.{SCHEME_META}: ant-backing-it-up refuses a node without it",
        path.display()
    );
    Ok(registration)
}

async fn register_external_service(node: &str) -> Result<(), anyhow::Error> {
    let registration = external_registration(&external_services_dir()?, node)?;
    let service = registration["Service"]["Service"]
        .as_str()
        .context("the registration names no Service.Service")?;
    let consul = Consul::find(None).await?;
    consul.put("/v1/catalog/register", &registration).await?;
    eprintln!("Registered {service} on {node}");

    let registered: Vec<serde_json::Value> = consul
        .get(&format!(
            "/v1/catalog/service/{service}?filter=Node%20%3D%3D%20%22{node}%22"
        ))
        .await?;
    println!("{}", serde_json::to_string_pretty(&registered)?);
    Ok(())
}

fn find_client<'a>(clients: &'a [Client], client: &str) -> Result<&'a Client, anyhow::Error> {
    clients
        .iter()
        .find(|c| c.client == client)
        .with_context(|| format!("clients.json names no client {client}"))
}

/// Writes ant-archive-db's backup at `key`, or its newest, to stdout, as SQL.
async fn fetch_db_backup(
    secrets: &SecretStore,
    env: &str,
    client: &Client,
    key: Option<String>,
) -> Result<(), anyhow::Error> {
    let (sd, not_running_hint) = service_discovery(env)?;
    let store = StorageNodes::new(
        Arc::new(sd),
        read_logins(secrets, env, client)?,
        secrets.recipient()?,
        Retry::BACKUPS,
    );

    let key = match key {
        Some(key) => key,
        None => {
            let newest = store
                .list_backups(&backup_key_prefix(ARCHIVE_DB))
                .await
                .with_context(|| format!("listing {ARCHIVE_DB}'s backups: {not_running_hint}"))?
                .into_iter()
                .max_by_key(|b| b.created)
                .with_context(|| format!("the storage nodes have no backup of {ARCHIVE_DB}"))?;
            eprintln!("The newest backup, {} at {}", newest.key, newest.created);
            newest.key
        }
    };
    let encoding = BackupEncoding::of(&key).with_context(|| format!("unknown backup {key}"))?;

    let stored = store.fetch_backup(&key).await?;
    let compressed = secrets.decrypt(&stored, Path::new(&key))?;
    let bytes = backup_file::restore(&encoding, compressed.as_slice(), std::io::stdout().lock())
        .with_context(|| format!("decompressing {key}"))?;
    eprintln!("Wrote {bytes} bytes of SQL");
    Ok(())
}

fn clients() -> Result<Vec<Client>, anyhow::Error> {
    let path = GitState::new()
        .context("failed to find git root")?
        .root
        .join("projects/ant-archive-storage/clients.json");
    let file = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&file).with_context(|| format!("parsing {}", path.display()))
}

fn read_logins(
    secrets: &ant_zookeeper::secrets::SecretStore,
    env: &str,
    client: &Client,
) -> Result<HostUserPasswords, anyhow::Error> {
    Ok(secrets
        .load(SecretId::new(env, &client.secret, None))?
        .parse::<HostUserPasswords>()?)
}

/// The node's users: each client's login for it, its password hashed.
pub(crate) fn derive_node_auth(
    node: &str,
    clients: &[(&Client, &HostUserPasswords)],
) -> Result<UserHashes, anyhow::Error> {
    clients
        .iter()
        .map(|(client, logins)| {
            let login = logins
                .for_host(node)
                .with_context(|| format!("{} has no login for {node}", client.secret))?;
            Ok(UserHash::new(
                &login.user,
                &login.password,
                client.namespaces.clone(),
            ))
        })
        .collect::<Result<_, anyhow::Error>>()
        .map(Lines)
}

/// `logins` with `password` for `node`, its user kept, or the client's name for a node it had
/// no login for.
pub(crate) fn with_password(
    logins: &HostUserPasswords,
    node: &str,
    client: &str,
    password: &str,
) -> HostUserPasswords {
    let mut lines = logins.0.clone();
    match lines.iter_mut().find(|l| l.host == node) {
        Some(line) => line.password = password.to_string(),
        None => lines.push(HostUserPassword {
            host: node.to_string(),
            user: client.to_string(),
            password: password.to_string(),
        }),
    }
    Lines(lines)
}

#[cfg(test)]
mod test {
    use ant_library::secret::format::{HostUserPassword, HostUserPasswords, Lines, UserHash, MAIN};

    use super::{
        derive_node_auth, external_registration, external_services_dir, with_password, Client,
    };

    /// Applied to a database with every migration, twice, the storage explorer scenario shows
    /// ant-archive-fe each state it draws: nodes filling up and set aside, objects of many
    /// chunks, an overwritten version, a failed upload and more than a page of objects, for the
    /// dev client, which can read all of it.
    #[tokio::test]
    async fn storage_explorer_scenario_applies_again() {
        use ant_archive_db::AntArchiveDb;
        use ant_library::db::{DatabaseConfig, TypesOfAntsDatabase};
        use ant_library_test::db::TestDatabase;
        use ant_zookeeper::event_loop::migrate::{apply_one, apply_pending, MigrationTarget};

        use crate::cmd::tool::scenario::{migration_dir, scenario_path};

        let project = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("ant-archive-db");
        let db = TestDatabase::new("ant-archive-db").await;
        // Shell migrations, like 003, run psql, as ant-archive's dev.sh puts it on PATH.
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![db.binary_dir()];
        paths.extend(std::env::split_paths(&path));
        std::env::set_var("PATH", std::env::join_paths(paths).unwrap());
        let target = MigrationTarget {
            host: db.config.host.clone(),
            port: db.config.port,
            database: db.config.database_name.clone(),
            user: db.config.database_user.clone(),
            password: db.config.database_password.clone(),
            monitoring_password: Some("monitoring".to_string()),
            tls: None,
        };
        let scenario = scenario_path(&project.join("scenarios"), "storage-explorer").unwrap();

        apply_pending(&target, &migration_dir(&project).unwrap())
            .await
            .unwrap();
        apply_one(&target, &scenario).await.unwrap();
        apply_one(&target, &scenario).await.unwrap();

        let archive = AntArchiveDb::connect(&DatabaseConfig {
            migration_dirs: vec![],
            ..db.config.clone()
        })
        .await
        .unwrap();

        let (_, capabilities) = archive
            .authenticate_bearer("dev-bearer-token")
            .await
            .unwrap()
            .expect("the dev client logs in");
        assert!(capabilities.can_read_all_metadata);

        let nodes = archive.list_storage_nodes(None, None).await.unwrap();
        let fullness: Vec<(&str, bool, f64)> = nodes
            .iter()
            .map(|n| {
                (
                    n.host_id.as_str(),
                    n.is_active,
                    n.used_bytes as f64 / n.capacity_bytes as f64,
                )
            })
            .collect();
        assert_eq!(fullness.len(), 4, "{fullness:?}");
        assert_eq!(fullness[0].0, "local-node1", "ah dev's storage node");
        assert!(fullness[0].2 < 0.8, "{fullness:?}");
        assert!((0.8..0.95).contains(&fullness[1].2), "{fullness:?}");
        assert!(fullness[2].2 >= 0.95, "{fullness:?}");
        assert!(!fullness[3].1 && fullness[3].2 == 0.0, "{fullness:?}");

        let objects = archive
            .list_objects_with_prefix("b-dev", "", None, None)
            .await
            .unwrap();
        assert!(objects.len() > 100, "more than a page: {}", objects.len());
        assert!(objects.iter().all(|o| o.complete_chunks == o.chunks));
        let biggest = objects.iter().max_by_key(|o| o.chunks).unwrap();
        assert!(biggest.chunks > 100, "more than a page of chunks");

        let chunks = archive
            .list_chunks_with_placements(&biggest.object_id, None, Some(3))
            .await
            .unwrap();
        for chunk in &chunks {
            let nodes: Vec<&str> = chunk
                .shards
                .iter()
                .flat_map(|s| &s.placements)
                .map(|p| p.storage_node_id.as_str())
                .collect();
            assert_eq!(nodes.len(), 3, "a chunk's 3 replicas on 3 nodes");
        }

        let overwritten = archive
            .get_object_metadata("obj-scenario-photo-2-old")
            .await
            .unwrap()
            .unwrap();
        assert!(overwritten.deleted_at.is_some());
        let failed = archive
            .get_object_metadata("obj-scenario-failed")
            .await
            .unwrap()
            .unwrap();
        assert!(failed.complete_chunks < failed.chunks);
        assert!(!objects.iter().any(|o| o.object_id == failed.object_id));
    }

    #[test]
    fn every_external_services_file_registers_its_node() {
        let dir = external_services_dir().unwrap();
        let nodes: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .map(|p| p.file_stem().unwrap().to_string_lossy().to_string())
            .collect();
        assert!(!nodes.is_empty(), "no files in {}", dir.display());

        for node in nodes {
            let registration = external_registration(&dir, &node).unwrap();
            assert_eq!(registration["Node"], node.as_str());
        }
    }

    #[test]
    fn a_node_without_a_file_is_refused_naming_the_nodes_that_have_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("alex01.json"), "{}").unwrap();

        let err = external_registration(dir.path(), "antworker003").unwrap_err();

        assert!(err.to_string().contains("alex01"), "{err}");
    }

    #[test]
    fn a_file_whose_node_isnt_its_name_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("alex01.json"),
            r#"{"Node": "hisbaan01", "Service": {"Meta": {"scheme": "https"}}}"#,
        )
        .unwrap();

        let err = external_registration(dir.path(), "alex01").unwrap_err();

        assert!(err.to_string().contains("hisbaan01"), "{err}");
    }

    #[test]
    fn a_file_without_a_scheme_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("alex01.json"),
            r#"{"Node": "alex01", "Service": {"Meta": {"role": "prod"}}}"#,
        )
        .unwrap();

        let err = external_registration(dir.path(), "alex01").unwrap_err();

        assert!(err.to_string().contains("scheme"), "{err}");
    }

    fn client(name: &str, namespaces: &[&str]) -> Client {
        Client {
            client: name.to_string(),
            secret: format!("{name}_storage_client_auths"),
            namespaces: namespaces.iter().map(|n| n.to_string()).collect(),
        }
    }

    fn logins(lines: &[(&str, &str, &str)]) -> HostUserPasswords {
        Lines(
            lines
                .iter()
                .map(|(host, user, password)| HostUserPassword {
                    host: host.to_string(),
                    user: user.to_string(),
                    password: password.to_string(),
                })
                .collect(),
        )
    }

    #[test]
    fn node_auth_is_each_clients_login_for_the_node_hashed() {
        let archive = client("ant-archive", &[MAIN]);
        let backups = client("ant-backing-it-up", &[".sys-bootstrap"]);
        let archive_logins = logins(&[
            ("antworker003", "ant-archive-username-oh", "one"),
            ("hisbaan01", "ant-archive-username-b7", "two"),
        ]);
        let backup_logins = logins(&[("hisbaan01", "ant-backing-it-up", "three")]);

        let auth = derive_node_auth(
            "hisbaan01",
            &[(&archive, &archive_logins), (&backups, &backup_logins)],
        )
        .unwrap();

        assert_eq!(
            auth,
            Lines(vec![
                UserHash::new("ant-archive-username-b7", "two", vec![MAIN.to_string()]),
                UserHash::new(
                    "ant-backing-it-up",
                    "three",
                    vec![".sys-bootstrap".to_string()]
                ),
            ])
        );
    }

    #[test]
    fn node_auth_refuses_a_node_a_client_has_no_login_for() {
        let archive = client("ant-archive", &[MAIN]);
        let archive_logins = logins(&[("antworker003", "ant-archive-username-oh", "one")]);

        let err = derive_node_auth("alex01", &[(&archive, &archive_logins)]).unwrap_err();

        assert!(
            err.to_string().contains("ant-archive_storage_client_auths"),
            "{err}"
        );
    }

    #[test]
    fn a_new_password_replaces_the_nodes_and_keeps_its_user() {
        let before = logins(&[
            ("antworker003", "ant-archive-username-oh", "one"),
            ("hisbaan01", "ant-archive-username-b7", "two"),
        ]);

        let after = with_password(&before, "hisbaan01", "ant-archive", "new");

        assert_eq!(
            after,
            logins(&[
                ("antworker003", "ant-archive-username-oh", "one"),
                ("hisbaan01", "ant-archive-username-b7", "new"),
            ])
        );
    }

    #[test]
    fn a_new_password_for_a_node_without_one_logs_in_as_the_client() {
        let before = logins(&[("antworker003", "ant-archive-username-oh", "one")]);

        let after = with_password(&before, "alex01", "ant-archive", "new");

        assert_eq!(
            after,
            logins(&[
                ("antworker003", "ant-archive-username-oh", "one"),
                ("alex01", "ant-archive", "new"),
            ])
        );
    }
}
