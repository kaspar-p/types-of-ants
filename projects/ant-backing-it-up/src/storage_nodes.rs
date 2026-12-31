//! ant-archive-db's backups, on the storage nodes themselves, in their `.sys-bootstrap` namespace:
//! ant-archive reads every object through ant-archive-db, so it can't hold the backup that
//! restores it. See docs/design/2026-12-24-archive-db-backups.md.
//!
//! The nodes are every ant-archive-storage in Consul's catalog, healthy or not: hisbaan01 and
//! alex01 run no Consul agent, so nothing checks their health. A node that fails a request fails
//! the backup, after a few tries, and is never skipped.

use std::{collections::HashMap, future::Future, io::Write, path::Path, sync::Arc, time::Duration};

use ant_archive_storage_client::{AntArchiveStorageError, AntArchiveStorageNodeClient};
use ant_library::{
    http,
    ring::{Ring, RingNode},
    sd::{reader::ServiceDiscovery, writer::SCHEME_META},
    secret::format::HostUserPasswords,
    tls::Files,
};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use futures::future::join_all;
use sha2::{Digest, Sha256};
use tracing::warn;

use crate::{rotation::BackupStore, slots::SlotEntry};

/// The storage nodes' namespace for backups: ant-archive's `main` never lists them, so its vacuum
/// never deletes them as orphans.
pub const NAMESPACE: &str = ".sys-bootstrap";

const SERVICE: &str = "ant-archive-storage";

const LIST_PAGE: usize = 1000;

#[derive(Debug, thiserror::Error)]
pub enum StorageNodesError {
    #[error("reading the storage nodes from Consul's catalog")]
    Discovery(#[source] anyhow::Error),

    #[error("{0} registers no {SCHEME_META} in its service meta")]
    NoScheme(String),

    #[error("ant_backing_it_up_storage_client_auths has no login for {0}")]
    NoLogin(String),

    #[error("a client for {0}")]
    Client(String, #[source] http::Error),

    #[error("a backup is put on {need} storage nodes, and Consul's catalog has {have}")]
    TooFewNodes { have: usize, need: usize },

    #[error("{node}")]
    Node {
        node: String,
        #[source]
        source: AntArchiveStorageError,
    },

    #[error("encrypting the backup")]
    Encrypt(#[source] std::io::Error),

    #[error("no storage node has {0}")]
    Missing(String),
}

/// How often a request to a node is tried before it fails the backup, waiting `backoff`, then
/// twice that, between tries.
#[derive(Debug, Clone, Copy)]
pub struct Retry {
    pub attempts: usize,
    pub backoff: Duration,
}

impl Retry {
    /// Tries over about half a minute: a node restarting comes back within it.
    pub const BACKUPS: Retry = Retry {
        attempts: 4,
        backoff: Duration::from_secs(4),
    };

    async fn run<T, F, Fut>(&self, what: &str, mut request: F) -> Result<T, AntArchiveStorageError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, AntArchiveStorageError>>,
    {
        let mut backoff = self.backoff;
        let mut attempt = 1;
        loop {
            match request().await {
                Ok(value) => return Ok(value),
                Err(e) if attempt < self.attempts => {
                    warn!(
                        "{what}: try {attempt} of {} failed, again in {backoff:?}: {}",
                        self.attempts,
                        ant_library::errors::chain(&e)
                    );
                    tokio::time::sleep(backoff).await;
                    backoff *= 2;
                    attempt += 1;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

#[derive(Debug, Clone)]
struct Node {
    name: String,
    client: AntArchiveStorageNodeClient,
}

/// On the ring at the hash of its Consul node's name. Its placements aren't ant-archive's, which
/// hashes ant-archive-db's ids, and don't need to be: `.sys-bootstrap` is a namespace of its own.
impl RingNode for Node {
    fn ring_id(&self) -> &str {
        &self.name
    }
}

/// Backups, encrypted to the laptop's identity, on the storage nodes.
#[derive(Clone)]
pub struct StorageNodes {
    sd: Arc<ServiceDiscovery>,
    /// Reaches each node as this process's identity: over mutual TLS to the fleet's, over its own
    /// TLS to a friend's.
    storage: Arc<http::Client>,
    /// One login per node, ant-backing-it-up's own, granted only `.sys-bootstrap`.
    logins: HostUserPasswords,
    /// The Keychain identity's public key: the host writes backups and can't read them.
    recipient: age::pq::Recipient,
    retry: Retry,
    /// The nodes each backup is put on.
    replication_factor: usize,
}

impl StorageNodes {
    /// As `identity`: `Files::from_env()` on a host, the person's on the laptop.
    pub fn new(
        sd: Arc<ServiceDiscovery>,
        identity: Option<Files>,
        logins: HostUserPasswords,
        recipient: age::pq::Recipient,
        retry: Retry,
        replication_factor: usize,
    ) -> Self {
        StorageNodes {
            storage: Arc::new(http::Client::new(sd.clone(), SERVICE, identity)),
            sd,
            logins,
            recipient,
            retry,
            replication_factor,
        }
    }

    /// Every storage node in the catalog, on the ring.
    async fn nodes(&self) -> Result<Ring<Node>, StorageNodesError> {
        let instances = self
            .sd
            .resolve_catalog(SERVICE)
            .await
            .map_err(StorageNodesError::Discovery)?;

        let nodes = instances
            .into_iter()
            .map(|instance| {
                if !instance.meta.contains_key(SCHEME_META) {
                    return Err(StorageNodesError::NoScheme(instance.node.clone()));
                }
                let login = self
                    .logins
                    .for_host(&instance.node)
                    .ok_or_else(|| StorageNodesError::NoLogin(instance.node.clone()))?;
                let (client, base) = self
                    .storage
                    .base_of(&instance)
                    .map_err(|e| StorageNodesError::Client(instance.node.clone(), e))?;
                Ok(Node {
                    client: AntArchiveStorageNodeClient::new(
                        &instance.node,
                        &instance.node,
                        client,
                        base,
                        &login.user,
                        &login.password,
                    )
                    .in_namespace(NAMESPACE),
                    name: instance.node,
                })
            })
            .collect::<Result<Vec<_>, StorageNodesError>>()?;
        Ok(Ring::new(nodes))
    }

    /// The backup at `key`, as it's stored: encrypted to the identity. From the first node that has
    /// it, in the order the ring puts it on them; a node that fails is passed over, a restore needs
    /// only one copy.
    pub async fn fetch_backup(&self, key: &str) -> Result<Vec<u8>, StorageNodesError> {
        let tek = tek(key);
        let mut failed = None;
        for node in self.nodes().await?.order(key) {
            let res = self
                .retry
                .run(&format!("getting {key} from {}", node.name), || {
                    node.client.get(key, &tek)
                })
                .await;
            match res {
                Ok(Some(stored)) => return Ok(stored),
                Ok(None) => {}
                Err(source) => {
                    warn!(
                        "ANT-ERR-208: getting {key} from {}: {}",
                        node.name,
                        ant_library::errors::chain(&source)
                    );
                    failed = Some(StorageNodesError::Node {
                        node: node.name,
                        source,
                    });
                }
            }
        }
        Err(failed.unwrap_or_else(|| StorageNodesError::Missing(key.to_string())))
    }
}

/// The key a node checks a backup it's sent with, from the backup's key: the node checks that what
/// it's sent decrypts, never reads it. The backup is age-encrypted inside it, so a TEK anyone can
/// work out gives nothing away, and a restore needs nothing stored to find it.
fn tek(key: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"ant-backing-it-up tek\0")
        .chain_update(key.as_bytes())
        .finalize()
        .into()
}

/// The file at `path`, encrypted to `recipient`.
fn encrypt(recipient: &age::pq::Recipient, path: &Path) -> Result<Vec<u8>, StorageNodesError> {
    let encryptor =
        age::Encryptor::with_recipients(std::iter::once(recipient as &dyn age::Recipient))
            .map_err(|e| StorageNodesError::Encrypt(std::io::Error::other(e)))?;
    let mut encrypted = vec![];
    let mut writer = encryptor
        .wrap_output(&mut encrypted)
        .map_err(StorageNodesError::Encrypt)?;
    let mut file = std::fs::File::open(path).map_err(StorageNodesError::Encrypt)?;
    std::io::copy(&mut file, &mut writer).map_err(StorageNodesError::Encrypt)?;
    writer.flush().map_err(StorageNodesError::Encrypt)?;
    writer.finish().map_err(StorageNodesError::Encrypt)?;
    Ok(encrypted)
}

impl BackupStore for StorageNodes {
    type Error = StorageNodesError;

    /// Every node's backups under `key_prefix`, each once, created when its oldest copy was put.
    /// A node that fails fails the listing: slots worked out from some nodes aren't the ones
    /// worked out from all of them.
    async fn list_backups(&self, key_prefix: &str) -> Result<Vec<SlotEntry>, StorageNodesError> {
        let mut created: HashMap<String, DateTime<Utc>> = HashMap::new();
        for node in self.nodes().await?.nodes() {
            let mut after: Option<String> = None;
            loop {
                let page = self
                    .retry
                    .run(&format!("listing {}", node.name), || {
                        node.client
                            .list_blobs(after.as_deref(), LIST_PAGE, Some(key_prefix))
                    })
                    .await
                    .map_err(|source| StorageNodesError::Node {
                        node: node.name.clone(),
                        source,
                    })?;
                for blob in page.blobs {
                    let Some(key) = blob.key else { continue };
                    created
                        .entry(key)
                        .and_modify(|c| *c = (*c).min(blob.modified))
                        .or_insert(blob.modified);
                }
                match page.next {
                    Some(next) => after = Some(next),
                    None => break,
                }
            }
        }

        Ok(created
            .into_iter()
            .map(|(key, created)| SlotEntry {
                id: key.clone(),
                key,
                created,
            })
            .collect())
    }

    /// Encrypts the backup, then puts it on the `replication_factor` nodes the ring picks for its
    /// key, or fails.
    async fn put_backup(&self, key: &str, path: &Path) -> Result<(), StorageNodesError> {
        let nodes = self.nodes().await?;
        let placed =
            nodes
                .place(key, self.replication_factor)
                .ok_or(StorageNodesError::TooFewNodes {
                    have: nodes.len(),
                    need: self.replication_factor,
                })?;

        let recipient = self.recipient.clone();
        let path = path.to_path_buf();
        let encrypted = tokio::task::spawn_blocking(move || encrypt(&recipient, &path))
            .await
            .expect("encryption panicked")?;
        let encrypted = Bytes::from(encrypted);
        let tek = tek(key);

        let puts = placed.iter().map(|node| {
            let encrypted = encrypted.clone();
            async move {
                self.retry
                    .run(&format!("putting {key} on {}", node.name), || {
                        node.client.put(key, &tek, encrypted.clone())
                    })
                    .await
                    .map_err(|source| StorageNodesError::Node {
                        node: node.name.clone(),
                        source,
                    })
            }
        });
        join_all(puts).await.into_iter().collect()
    }

    /// Deletes the backup from every node, not only the ones the ring picks now: there's no record
    /// of where it was put, and the ring moves when a node joins or leaves. Returns false if no
    /// node had it.
    async fn delete_backup(&self, key: &str) -> Result<bool, StorageNodesError> {
        let nodes = self.nodes().await?;
        let deletes = nodes.nodes().iter().map(|node| async move {
            self.retry
                .run(&format!("deleting {key} from {}", node.name), || {
                    node.client.delete(key)
                })
                .await
                .map_err(|source| StorageNodesError::Node {
                    node: node.name.clone(),
                    source,
                })
        });
        let deleted = join_all(deletes)
            .await
            .into_iter()
            .collect::<Result<Vec<bool>, _>>()?;
        Ok(deleted.into_iter().any(|d| d))
    }
}
