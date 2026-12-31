//! ant-archive-db's backups, on the storage nodes: real ant-archive-storage nodes, found in a real
//! Consul agent's catalog as ant-archive finds them.

use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use ant_archive_storage::{make_routes, metrics::Metrics, AntArchiveStorageState};
use ant_backing_it_up::{
    storage_nodes::{Retry, StorageNodes, NAMESPACE},
    BackupStore,
};
use ant_library::{
    env::DEFAULT_REPLICATION_FACTOR,
    identity::service_name,
    metrics::Telemetry,
    sd::{reader::ServiceDiscovery, Role},
    secret::format::{HostUserPassword, HostUserPasswords, Lines},
    serve::serve_mtls,
    tls::{serving_in, Files},
};
use ant_library_test::{consul_fixture::ConsulFixture, tls_fixture::Ca};
use tempfile::TempDir;
use tracing_test::traced_test;

const PROJECT_PREFIX: &str = "ant-backing-it-up/backups/ant-archive-db/";

/// Storage nodes, each in the catalog as the fleet's are, serving mutual TLS to the callers
/// ant-archive-storage's anthill.json names, and the store backing up to them as
/// ant-backing-it-up.
struct Fleet {
    _consul: ConsulFixture,
    _servers: Vec<tokio::task::JoinHandle<()>>,
    /// The nodes' certificate and ant-backing-it-up's, kept until the fleet drops.
    _certificates: (TempDir, TempDir),
    roots: Vec<(String, TempDir)>,
    identity: age::pq::Identity,
    store: StorageNodes,
}

impl Fleet {
    /// The nodes holding a copy of `key`, by name: a blob in `.sys-bootstrap`, never in `main`.
    fn holders(&self) -> Vec<String> {
        let mut holders = vec![];
        for (node, root) in &self.roots {
            assert_eq!(blobs_under(&root.path().join("blobs")), 0, "{node}'s main");
            if blobs_under(&root.path().join(NAMESPACE).join("blobs")) > 0 {
                holders.push(node.clone());
            }
        }
        holders
    }
}

/// Blobs under `dir`, keys beside them not counted.
fn blobs_under(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .map(|e| e.unwrap().path())
        .map(|path| {
            if path.is_dir() {
                blobs_under(&path)
            } else {
                usize::from(path.extension().is_none())
            }
        })
        .sum()
}

/// A node in the catalog, deployed by typesofants as the fleet's are.
async fn register(consul: &ConsulFixture, node: &str, port: u16, scheme: Option<&str>) {
    let mut meta = serde_json::json!({ "role": "prod" });
    if let Some(scheme) = scheme {
        meta["scheme"] = scheme.into();
    }
    reqwest::Client::new()
        .put(format!(
            "http://localhost:{}/v1/catalog/register",
            consul.port()
        ))
        .json(&serde_json::json!({
            "Node": node,
            "Address": "127.0.0.1",
            "Service": {
                "ID": format!("ant-archive-storage-on-{node}"),
                "Service": "ant-archive-storage",
                "Port": port,
                "Meta": meta,
                "Tags": ["typesofants:service"],
            },
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
}

/// A port nothing listens on, like a node that's down.
async fn dead_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
}

fn logins(nodes: &[&str]) -> HostUserPasswords {
    Lines(
        nodes
            .iter()
            .map(|node| HostUserPassword {
                host: node.to_string(),
                user: "ant-backing-it-up".to_string(),
                password: "backup-password".to_string(),
            })
            .collect(),
    )
}

async fn fleet_of(
    up: &[&str],
    down: &[&str],
    logins: HostUserPasswords,
    replication_factor: usize,
) -> Fleet {
    unsafe {
        std::env::set_var(
            "TYPESOFANTS_SECRET_DIR",
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/integration/test-secrets"),
        );
        // The nodes serve as prod's, admitting prod's callers.
        std::env::set_var("TYPESOFANTS_ENV", "prod");
    }
    let consul = ConsulFixture::new().await;
    let ca = Ca::new("test root");
    let node_certificate = ca.issue(&service_name("ant-archive-storage", "prod"));
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ant-archive-storage");

    let mut servers = vec![];
    let mut roots = vec![];
    for node in up {
        let root = TempDir::new().unwrap();
        let mut telemetry = Telemetry::new("ant-archive-storage");
        let metrics = telemetry.register(Metrics::register);
        let state = AntArchiveStorageState::load(root.path().to_path_buf(), metrics)
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mtls = serving_in(&project, Some(Files::new(node_certificate.path())))
            .unwrap()
            .expect("ant-archive-storage serves mutual TLS");
        let app = make_routes(state, &telemetry).unwrap();
        servers.push(tokio::spawn(async move {
            serve_mtls(listener, app, mtls).await.unwrap();
        }));
        register(&consul, node, port, Some("https")).await;
        roots.push((node.to_string(), root));
    }
    for node in down {
        register(&consul, node, dead_port().await, Some("https")).await;
    }

    let caller = ca.issue(&service_name("ant-backing-it-up", "prod"));
    let identity = age::pq::Identity::generate();
    let store = StorageNodes::new(
        Arc::new(ServiceDiscovery::new(consul.port(), Role::Prod)),
        Some(Files::new(caller.path())),
        logins,
        identity.to_public(),
        Retry {
            attempts: 2,
            backoff: Duration::from_millis(10),
        },
        replication_factor,
    );
    Fleet {
        _consul: consul,
        _servers: servers,
        _certificates: (node_certificate, caller),
        roots,
        identity,
        store,
    }
}

async fn fleet(up: &[&str], down: &[&str]) -> Fleet {
    let all: Vec<&str> = up.iter().chain(down).copied().collect();
    fleet_of(up, down, logins(&all), DEFAULT_REPLICATION_FACTOR).await
}

/// A dump on disk, as ant-backing-it-up saves one before it's put.
fn dump(contents: &[u8]) -> tempfile::NamedTempFile {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), contents).unwrap();
    file
}

fn key(n: usize) -> String {
    format!("{PROJECT_PREFIX}pgdumpbackup.{n}.bak.sql.zst")
}

#[tokio::test]
#[traced_test]
async fn a_backup_is_put_on_three_of_four_nodes_in_sys_bootstrap() {
    let fleet = fleet(&["node-a", "node-b", "node-c", "node-d"], &[]).await;

    fleet
        .store
        .put_backup(&key(1), dump(b"a dump").path())
        .await
        .unwrap();

    assert_eq!(fleet.holders().len(), 3, "{:?}", fleet.holders());
}

/// Beta has one storage node, and a replication factor of 1 for it.
#[tokio::test]
#[traced_test]
async fn a_backup_is_put_on_the_only_node_when_the_replication_factor_is_one() {
    let fleet = fleet_of(&["node-a"], &[], logins(&["node-a"]), 1).await;

    fleet
        .store
        .put_backup(&key(1), dump(b"a dump").path())
        .await
        .unwrap();

    assert_eq!(fleet.holders(), vec!["node-a".to_string()]);
}

/// The host that writes a backup can't read it: only the identity, on the laptop, decrypts it.
#[tokio::test]
#[traced_test]
async fn a_backup_reads_back_only_with_the_identity() {
    let fleet = fleet(&["node-a", "node-b", "node-c", "node-d"], &[]).await;
    fleet
        .store
        .put_backup(&key(1), dump(b"select 'a dump';").path())
        .await
        .unwrap();

    let stored = fleet.store.fetch_backup(&key(1)).await.unwrap();

    assert!(!stored.windows(b"a dump".len()).any(|w| w == b"a dump"));
    let mut plaintext = vec![];
    age::Decryptor::new(stored.as_slice())
        .unwrap()
        .decrypt(std::iter::once(&fleet.identity as &dyn age::Identity))
        .unwrap()
        .read_to_end(&mut plaintext)
        .unwrap();
    assert_eq!(plaintext, b"select 'a dump';");
}

#[tokio::test]
#[traced_test]
async fn backups_are_listed_once_whatever_nodes_hold_them() {
    let fleet = fleet(&["node-a", "node-b", "node-c", "node-d"], &[]).await;
    for n in 1..=3 {
        fleet
            .store
            .put_backup(&key(n), dump(b"a dump").path())
            .await
            .unwrap();
    }
    fleet
        .store
        .put_backup(
            "ant-backing-it-up/backups/ant-archive-db-2/pgdumpbackup.1.bak.sql.zst",
            dump(b"another project").path(),
        )
        .await
        .unwrap();

    let mut keys: Vec<String> = fleet
        .store
        .list_backups(PROJECT_PREFIX)
        .await
        .unwrap()
        .into_iter()
        .map(|b| b.key)
        .collect();
    keys.sort();

    assert_eq!(keys, vec![key(1), key(2), key(3)]);
}

#[tokio::test]
#[traced_test]
async fn a_deleted_backup_is_gone_from_every_node() {
    let fleet = fleet(&["node-a", "node-b", "node-c", "node-d"], &[]).await;
    fleet
        .store
        .put_backup(&key(1), dump(b"a dump").path())
        .await
        .unwrap();

    assert!(fleet.store.delete_backup(&key(1)).await.unwrap());

    assert_eq!(fleet.holders(), Vec::<String>::new());
    assert!(fleet
        .store
        .list_backups(PROJECT_PREFIX)
        .await
        .unwrap()
        .is_empty());
    assert!(!fleet.store.delete_backup(&key(1)).await.unwrap());
}

/// No node is skipped: a backup is on its 3 nodes, or it failed.
#[tokio::test]
#[traced_test]
async fn a_backup_fails_when_a_node_it_is_put_on_is_down() {
    let fleet = fleet(&["node-a", "node-b"], &["node-c"]).await;

    let res = fleet
        .store
        .put_backup(&key(1), dump(b"a dump").path())
        .await;

    assert!(res.is_err());
}

/// Slots worked out from some of the nodes aren't the ones worked out from all of them.
#[tokio::test]
#[traced_test]
async fn listing_fails_when_any_node_is_down() {
    let fleet = fleet(&["node-a", "node-b", "node-c"], &["node-d"]).await;

    let res = fleet.store.list_backups(PROJECT_PREFIX).await;

    assert!(res.is_err());
}

#[tokio::test]
#[traced_test]
async fn a_backup_fails_when_a_node_has_no_scheme() {
    let fleet = fleet(&["node-a", "node-b", "node-c"], &[]).await;
    register(&fleet._consul, "node-d", dead_port().await, None).await;

    let res = fleet.store.list_backups(PROJECT_PREFIX).await;

    assert!(
        ant_library::errors::chain(&res.unwrap_err()).contains("node-d"),
        "the error names the node"
    );
}

#[tokio::test]
#[traced_test]
async fn a_backup_fails_when_a_node_has_no_login() {
    let fleet = fleet_of(
        &["node-a", "node-b", "node-c"],
        &[],
        logins(&["node-a", "node-b"]),
        DEFAULT_REPLICATION_FACTOR,
    )
    .await;

    let res = fleet
        .store
        .put_backup(&key(1), dump(b"a dump").path())
        .await;

    assert!(
        ant_library::errors::chain(&res.unwrap_err()).contains("node-c"),
        "the error names the node"
    );
}
