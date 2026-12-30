use std::collections::HashSet;

use ant_archive_storage_client::AntArchiveStorageNodeClient;
use ant_library::{
    ring::{Ring, RingNode},
    secret::{format::HostUserPasswords, load_secret},
};
use tracing::{error, info, warn};

use crate::{AntArchiveError, AntArchiveState};

/// The storage nodes' service in Consul.
pub const STORAGE: &str = "ant-archive-storage";

#[derive(Debug, Clone)]
pub struct HashRingNode {
    pub node_id: String,
    pub host_id: String,
    pub client: AntArchiveStorageNodeClient,
}

impl std::fmt::Display for HashRingNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.host_id, self.node_id)
    }
}

/// On the ring at the hash of its storage_node_id, as ant-archive-db records it.
impl RingNode for HashRingNode {
    fn ring_id(&self) -> &str {
        &self.node_id
    }
}

pub async fn resolve_storage_nodes(
    state: &AntArchiveState,
) -> Result<Ring<HashRingNode>, AntArchiveError> {
    Ok(Ring::new(resolve_storage_node_clients(state).await?))
}

/// Every storage node currently in service discovery that's registered in the database, reached as
/// Consul says: over mutual TLS to the fleet's, over its own TLS to a friend's.
pub async fn resolve_storage_node_clients(
    state: &AntArchiveState,
) -> Result<Vec<HashRingNode>, AntArchiveError> {
    let logins = load_secret("ant_archive_storage_client_auths")?.parse::<HostUserPasswords>()?;
    let endpoints = state.sd.resolve_all(STORAGE).await;

    let mut nodes = vec![];

    for ep in &endpoints {
        let login = logins.for_host(&ep.node).ok_or(anyhow::Error::msg(format!(
            "No credentials for node: {}",
            ep.node
        )))?;
        if let Some(node_id) = state
            .db
            .get_storage_node_by_node_name_or_id(&ep.node)
            .await?
        {
            let (client, base) = state.storage.base_of(ep).map_err(anyhow::Error::from)?;
            nodes.push(HashRingNode {
                node_id: node_id.clone(),
                host_id: ep.node.clone(),
                client: AntArchiveStorageNodeClient::new(
                    node_id.clone(),
                    ep.node.clone(),
                    client,
                    base,
                    &login.user,
                    &login.password,
                ),
            });
        } else {
            warn!(
                "Failed to associate [{}] with any host_id of a storage node!",
                ep.node
            )
        }
    }

    Ok(nodes)
}

#[derive(Clone)]
pub(crate) struct Placement {
    pub node: AntArchiveStorageNodeClient,
}

/// `num_placements_to_find` nodes for `object_id`'s shards, `size` bytes on each, each with its
/// room reserved, so no upload placed at the same time, on any instance, is given the same room.
#[tracing::instrument(skip(state))]
async fn calculate_placements(
    state: &AntArchiveState,

    object_id: &str,
    size: usize,

    num_placements_to_find: i32,

    required_node: Option<&str>,
    disqualified: &HashSet<String>,
) -> Result<Vec<Placement>, AntArchiveError> {
    let storage_nodes = resolve_storage_nodes(state).await?;

    // Every node in ring order for the object: the database reserves the first with room.
    let candidates: Vec<HashRingNode> = storage_nodes
        .order(object_id)
        .into_iter()
        .filter(|node| !disqualified.contains(&node.node_id))
        .collect();
    let forced = required_node.and_then(|req| {
        candidates
            .iter()
            .find(|node| node.host_id == req || node.node_id == req)
    });
    if let Some(node) = forced {
        info!("Forcing the use of {node}");
    }

    let ids: Vec<String> = candidates.iter().map(|n| n.node_id.clone()).collect();
    let Some(reserved) = state
        .db
        .reserve_storage(
            object_id,
            &ids,
            forced.map(|n| n.node_id.as_str()),
            num_placements_to_find as usize,
            size as i64,
        )
        .await?
    else {
        error!(
            "Asked for {num_placements_to_find} nodes with room for {} each, but fewer of {} have it",
            humansize::format_size(size, humansize::DECIMAL),
            storage_nodes.len()
        );
        return Err(AntArchiveError::InsufficientStorage);
    };

    Ok(reserved
        .iter()
        .map(|id| Placement {
            node: candidates
                .iter()
                .find(|node| &node.node_id == id)
                .expect("reserved one of the candidates")
                .client
                .clone(),
        })
        .collect())
}

/// Here, id means the object or chunk or whatever bytes need to be placed.
/// It's compared to the hashed identities of the nodes to determine ring placement.
pub(crate) async fn place_group(
    state: &AntArchiveState,

    id: &str,
    size: usize,

    num_placements_to_find: i32,

    required_node: Option<&str>,
) -> Result<Vec<Placement>, AntArchiveError> {
    return calculate_placements(
        state,
        id,
        size,
        num_placements_to_find,
        required_node,
        &HashSet::new(),
    )
    .await;
}

/// If replication fails to a node, we want to find a replacement that excludes that node
pub(crate) async fn find_replacement(
    state: &AntArchiveState,

    id: &str,
    size: usize,

    disqualified: &HashSet<String>,
) -> Result<Placement, AntArchiveError> {
    info!("Finding replacement!");
    let placement = calculate_placements(state, id, size, 1, None, disqualified)
        .await?
        .remove(0);

    Ok(placement)
}
