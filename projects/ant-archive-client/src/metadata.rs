//! `/m`: what ant-archive-db records about objects and where their bytes are, never the bytes.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// An object: a version of a key's bytes. Fields past `created_at` are read as their defaults from
/// an ant-archive that doesn't send them yet.
#[derive(Debug, Serialize, Deserialize)]
pub struct ObjectMetadata {
    pub id: String,
    pub key: String,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub bucket_id: String,
    /// Its chunks' bytes, before redundancy.
    #[serde(default)]
    pub size_bytes: i64,
    #[serde(default)]
    pub chunks: i64,
    /// Chunks whose every shard is placed. Fewer than `chunks` while it's uploading, or if its
    /// upload failed.
    #[serde(default)]
    pub complete_chunks: i64,
    #[serde(default)]
    pub chunk_strategy: String,
    #[serde(default)]
    pub redundancy_strategy: String,
    #[serde(default)]
    pub kek_id: String,
    #[serde(default)]
    pub kek_alias: Option<String>,
    /// When its key was deleted or overwritten, which starts the vacuum's grace period. A listing
    /// only has objects without one.
    #[serde(default)]
    pub deleted_at: Option<DateTime<Utc>>,
}

/// Sorted by key.
#[derive(Debug, Serialize, Deserialize)]
pub struct ListObjectsResponse {
    pub objects: Vec<ObjectMetadata>,
}

/// A storage node ant-archive places shards on.
#[derive(Debug, Serialize, Deserialize)]
pub struct StorageNode {
    pub storage_node_id: String,
    /// Its name in service discovery.
    pub host_id: String,
    pub protocol: String,
    /// Inactive nodes get no new shards.
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub deactivated_at: Option<DateTime<Utc>>,
    /// What ant-archive may place on it, which `used_bytes` plus a shard can't exceed.
    pub capacity_bytes: i64,
    /// Shard bytes placed on it and not yet purged by the vacuum, and the room uploads in progress
    /// hold on it for shards still to come, as placement counts them.
    pub used_bytes: i64,
    pub placements: i64,
}

/// Sorted by `storage_node_id`.
#[derive(Debug, Serialize, Deserialize)]
pub struct ListNodesResponse {
    pub nodes: Vec<StorageNode>,
}

/// A shard's copy on one storage node.
#[derive(Debug, Serialize, Deserialize)]
pub struct Placement {
    pub placement_id: String,
    pub storage_node_id: String,
    pub host_id: String,
    /// The key the node stores it under.
    pub storage_key: String,
    pub created_at: DateTime<Utc>,
}

/// One of a chunk's redundant pieces: a whole copy for replication.
#[derive(Debug, Serialize, Deserialize)]
pub struct Shard {
    pub shard_id: String,
    pub shard_index: i32,
    pub shard_size_bytes: i64,
    /// Lowercase hex.
    pub shard_checksum: String,
    pub placements: Vec<Placement>,
}

/// A slice of an object, at most ant-archive's chunk size.
#[derive(Debug, Serialize, Deserialize)]
pub struct Chunk {
    pub chunk_id: String,
    pub chunk_index: i32,
    pub chunk_size_bytes: i32,
    /// Every shard is placed.
    pub is_complete: bool,
    pub created_at: DateTime<Utc>,
    /// Sorted by `shard_index`.
    pub shards: Vec<Shard>,
}

/// Sorted by `chunk_index`.
#[derive(Debug, Serialize, Deserialize)]
pub struct ListChunksResponse {
    pub chunks: Vec<Chunk>,
}
