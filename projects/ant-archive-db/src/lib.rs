use std::{collections::HashMap, sync::Arc};

use ant_library::db::{
    database_connection, database_connection_discovered, ConnectionPool, DatabaseConfig,
    TypesOfAntsDatabase,
};
use ant_library::sd::{pg::PoolError, reader::ServiceDiscovery};
use anyhow::Context;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use stdext::function_name;
use tracing::{debug, instrument};

#[derive(Debug, thiserror::Error)]
pub enum AntArchiveDbError {
    #[error("connection pool failed: {0}")]
    Connection(#[from] bb8::RunError<PoolError>),

    #[error("query failed: {0}")]
    Query(#[from] anyhow::Error),
}

#[derive(Clone)]
pub struct AntArchiveDb {
    /// The pool every query goes through, for its metrics, see Telemetry::register_pool.
    pub pool: Arc<ConnectionPool>,
}

#[derive(Debug, Default)]
pub struct ClientCapabilities {
    pub can_select_storage_node: bool,
    /// Every bucket's listing and every object's chunks and placements, not only its own.
    pub can_read_all_metadata: bool,
}

pub struct ArchiveBucket {
    pub bucket_id: String,
    pub client_id: String,
    /// One of:
    ///     "public": world-readable, on the public internet!
    ///     "internal": ""
    ///     "private": ""
    pub read_policy: String,
}

/// What the last run of a job saw, handed to whoever acquires its lease.
#[derive(Debug, Clone)]
pub struct JobLease {
    pub last_activity: Option<DateTime<Utc>>,
    pub last_run_clean: bool,
}

/// A shard's copy on a storage node, belonging to an object that no key points to.
#[derive(Debug, Clone)]
pub struct UnreferencedPlacement {
    pub placement_id: String,
    pub storage_node_id: String,
    pub storage_key: String,
    /// Whether the object has been unreferenced for longer than the grace period.
    pub due: bool,
}

pub struct ArchiveObject {
    pub object_id: String,
    // pub size_bytes: i64,
    pub kek_id: String,
    pub kek_alias: Option<String>,

    pub chunk_strategy: String,
    pub redundancy_strategy: String,

    /// Used like Decrypt(chunk_ciphertext, dek, nonce_prefix) => chunk_plaintext
    pub nonce_prefix: Vec<u8>,

    /// The DEK, encrypted like Encrypt(KEK, dek_nonce)
    pub encrypted_dek: Vec<u8>,
    pub dek_nonce: Vec<u8>,

    pub tek_derivation_key: Option<Vec<u8>>,
}

pub struct ArchivePlacement {
    pub storage_node_id: String,
    pub storage_key: String,
    pub checksum: String,
}

pub struct ShardPlacement {
    pub shard_id: String,
    pub shard_idx: i32,
    pub storage_node_id: String,
    pub storage_key: String,
    pub checksum: Vec<u8>,
}

pub struct ObjectChunk {
    pub chunk_id: String,
    pub chunk_idx: i32,
}

/// A storage node, with what's placed on it.
#[derive(Debug, Clone)]
pub struct ArchiveStorageNode {
    pub storage_node_id: String,
    pub host_id: String,
    pub protocol: String,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub deactivated_at: Option<DateTime<Utc>>,
    pub capacity_bytes: i64,
    /// Everything on the node until the vacuum purges it: deleted and overwritten objects, and
    /// uploads in progress, as well as current objects. Counted in shard bytes, as the
    /// redundancy scheme produced them.
    pub used_bytes: i64,
    pub placements: i64,
}

/// An object, its key and what its chunks add up to.
#[derive(Debug, Clone)]
pub struct ArchiveObjectMetadata {
    pub object_id: String,
    pub bucket_id: String,
    pub key: String,
    pub created_at: DateTime<Utc>,
    pub size_bytes: i64,
    pub chunks: i64,
    pub complete_chunks: i64,
    pub chunk_strategy: String,
    pub redundancy_strategy: String,
    pub kek_id: String,
    pub kek_alias: Option<String>,
    pub deleted_at: Option<DateTime<Utc>>,
}

/// A chunk, its shards and where each is placed.
#[derive(Debug, Clone)]
pub struct ArchiveChunk {
    pub chunk_id: String,
    pub chunk_index: i32,
    pub chunk_size_bytes: i32,
    pub is_complete: bool,
    pub created_at: DateTime<Utc>,
    pub shards: Vec<ArchiveShard>,
}

#[derive(Debug, Clone)]
pub struct ArchiveShard {
    pub shard_id: String,
    pub shard_index: i32,
    pub shard_size_bytes: i64,
    pub shard_checksum: Vec<u8>,
    pub placements: Vec<PlacementOnNode>,
}

#[derive(Debug, Clone)]
pub struct PlacementOnNode {
    pub placement_id: String,
    pub storage_node_id: String,
    pub host_id: String,
    pub storage_key: String,
    pub created_at: DateTime<Utc>,
}

/// Every storage node and what's placed on it, `filter` narrowing which: placement and listing
/// count `used_bytes` the same way. An upload in progress counts the room it reserved, less what
/// it has placed so far, so its shards aren't counted twice.
fn storage_nodes_query(filter: &str) -> String {
    format!(
        "
        select
            n.storage_node_id,
            n.host_id,
            n.protocol,
            n.is_active,
            n.created_at,
            n.deactivated_at,
            n.capacity_bytes,
            (
                coalesce(sum(s.shard_size_bytes), 0) +
                coalesce((
                    select sum(greatest(r.reserved_bytes - coalesce((
                        select sum(rs.shard_size_bytes)
                        from archive_chunk rc
                            join archive_shard rs on rs.chunk_id = rc.chunk_id
                            join archive_placement rp on rp.shard_id = rs.shard_id
                        where
                            rc.object_id = r.object_id and
                            rp.storage_node_id = r.storage_node_id and
                            rp.deleted_at is null
                    ), 0), 0))
                    from archive_reservation r
                    where r.storage_node_id = n.storage_node_id
                ), 0)
            )::bigint as used_bytes,
            count(p.placement_id) as placements
        from archive_storage_node n
            left join archive_placement p on
                p.storage_node_id = n.storage_node_id and
                p.deleted_at is null
            left join archive_shard s on s.shard_id = p.shard_id
        where {filter}
        group by n.storage_node_id
        order by n.storage_node_id
        "
    )
}

fn storage_node(r: &tokio_postgres::Row) -> ArchiveStorageNode {
    ArchiveStorageNode {
        storage_node_id: r.get("storage_node_id"),
        host_id: r.get("host_id"),
        protocol: r.get("protocol"),
        is_active: r.get("is_active"),
        created_at: r.get("created_at"),
        deactivated_at: r.get("deactivated_at"),
        capacity_bytes: r.get("capacity_bytes"),
        used_bytes: r.get("used_bytes"),
        placements: r.get("placements"),
    }
}

/// Objects with their key, KEK and chunks, `{from}` joining `archive_object o` to the key
/// `archive_key k` it's listed under, then `{rest}` for its where, order and limit.
fn objects_query(from: &str, rest: &str) -> String {
    format!(
        "
        select
            o.object_id,
            coalesce(k.bucket_id, o.bucket_id) as bucket_id,
            coalesce(k.key, o.key) as key,
            o.created_at,
            coalesce(sum(c.chunk_size_bytes), 0)::bigint as size_bytes,
            count(c.chunk_id) as chunks,
            count(c.chunk_id) filter (where c.is_complete) as complete_chunks,
            o.chunk_strategy,
            o.redundancy_strategy,
            o.kek_id,
            kek.alias as kek_alias,
            o.deleted_at
        from {from}
            join archive_kek_version kek on kek.kek_id = o.kek_id
            left join archive_chunk c on c.object_id = o.object_id
        {rest}
        "
    )
}

fn object_metadata(r: &tokio_postgres::Row) -> ArchiveObjectMetadata {
    ArchiveObjectMetadata {
        object_id: r.get("object_id"),
        bucket_id: r.get("bucket_id"),
        key: r.get("key"),
        created_at: r.get("created_at"),
        size_bytes: r.get("size_bytes"),
        chunks: r.get("chunks"),
        complete_chunks: r.get("complete_chunks"),
        chunk_strategy: r.get("chunk_strategy"),
        redundancy_strategy: r.get("redundancy_strategy"),
        kek_id: r.get("kek_id"),
        kek_alias: r.get("kek_alias"),
        deleted_at: r.get("deleted_at"),
    }
}

#[async_trait]
impl TypesOfAntsDatabase for AntArchiveDb {
    async fn connect(config: &DatabaseConfig) -> Result<Self, anyhow::Error> {
        debug!(
            "Connecting to database postgresql://{}:{}/{}",
            config.host, config.port, config.database_name
        );
        let pool = database_connection(config).await?;
        Ok(Self {
            pool: Arc::new(pool),
        })
    }
}

impl AntArchiveDb {
    pub async fn connect_discovered(sd: Arc<ServiceDiscovery>) -> Result<Self, anyhow::Error> {
        let pool = database_connection_discovered(sd, "ant-archive-db", vec![]).await?;
        Ok(Self {
            pool: Arc::new(pool),
        })
    }

    #[instrument(skip(self))]
    pub async fn authenticate_bearer(
        &self,
        token: &str,
    ) -> Result<Option<(String, ClientCapabilities)>, AntArchiveDbError> {
        let hash = ant_library::crypto::make_token_hash(token);

        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT
                client_id, capability_can_select_storage_node, capability_can_read_all_metadata
                FROM archive_client WHERE token_hash = $1",
                &[&hash],
            )
            .await
            .context(function_name!())?;

        Ok(row.map(|r| {
            (
                r.get("client_id"),
                ClientCapabilities {
                    can_select_storage_node: r.get("capability_can_select_storage_node"),
                    can_read_all_metadata: r.get("capability_can_read_all_metadata"),
                },
            )
        }))
    }

    #[instrument(skip(self))]
    pub async fn set_client_capabilities(
        &self,
        client_id: &str,
        capabilities: &ClientCapabilities,
    ) -> Result<(), AntArchiveDbError> {
        self.pool
            .get()
            .await?
            .execute(
                "
                UPDATE archive_client
                SET
                    capability_can_select_storage_node = $2,
                    capability_can_read_all_metadata = $3
                WHERE client_id = $1
                ",
                &[
                    &client_id,
                    &capabilities.can_select_storage_node,
                    &capabilities.can_read_all_metadata,
                ],
            )
            .await
            .context(function_name!())?;
        Ok(())
    }

    #[instrument(skip(self))]
    pub async fn get_bucket(
        &self,
        bucket_id: &str,
    ) -> Result<Option<ArchiveBucket>, AntArchiveDbError> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT bucket_id, client_id, read_policy::text
                 FROM archive_bucket WHERE bucket_id = $1",
                &[&bucket_id],
            )
            .await
            .context(function_name!())?;

        Ok(row.map(|r| ArchiveBucket {
            bucket_id: r.get("bucket_id"),
            client_id: r.get("client_id"),
            read_policy: r.get("read_policy"),
        }))
    }

    #[instrument(skip(self))]
    pub async fn get_storage_node(
        &self,
        storage_node_id: &str,
    ) -> Result<Option<ArchiveStorageNode>, AntArchiveDbError> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                &storage_nodes_query("n.storage_node_id = $1"),
                &[&storage_node_id],
            )
            .await
            .context(function_name!())?;

        Ok(row.as_ref().map(storage_node))
    }

    /// Sorted by storage_node_id, those after `after`, at most `limit` or all of them.
    #[instrument(skip(self))]
    pub async fn list_storage_nodes(
        &self,
        after: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Vec<ArchiveStorageNode>, AntArchiveDbError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                &format!(
                    "{} limit $2",
                    storage_nodes_query("($1::text is null or n.storage_node_id > $1)")
                ),
                &[&after, &limit],
            )
            .await
            .context(function_name!())?;

        Ok(rows.iter().map(storage_node).collect())
    }

    /// Returns (node_id, protocol)
    /// where protocol is like 'http' or 'https' or something.
    #[instrument(skip(self))]
    pub async fn get_storage_node_by_node_name_or_id(
        &self,
        node_name_or_id: &str,
    ) -> Result<Option<(String, String)>, AntArchiveDbError> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "
                select storage_node_id, protocol
                from archive_storage_node
                where
                    (host_id = $1 or storage_node_id = $1) and
                    is_active = true
                ",
                &[&node_name_or_id],
            )
            .await
            .context(function_name!())?;
        Ok(row.map(|r| (r.get("storage_node_id"), r.get("protocol"))))
    }

    /// Returns (kek_id, alias) where alias is the human-readable string
    #[instrument(skip(self))]
    pub async fn get_active_kek(
        &self,
    ) -> Result<Option<(String, Option<String>)>, AntArchiveDbError> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "
                select kek_id, alias
                from archive_kek_version
                where
                    is_active = true
                order by created_at desc
                limit 1",
                &[],
            )
            .await
            .context(function_name!())?;

        Ok(row.map(|r| (r.get("kek_id"), r.get("alias"))))
    }

    #[instrument(skip(self))]
    pub async fn get_current_object(
        &self,
        bucket_id: &str,
        key: &str,
    ) -> Result<Option<ArchiveObject>, AntArchiveDbError> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "
                select
                    obj.object_id,
                    obj.kek_id,
                    kek.alias,
                    obj.encrypted_dek,
                    obj.nonce_prefix,
                    obj.chunk_strategy,
                    obj.redundancy_strategy,
                    obj.dek_nonce,
                    obj.tek_derivation_key
                from archive_key key
                    join archive_object obj on key.current_object_id = obj.object_id
                    join archive_kek_version kek on obj.kek_id = kek.kek_id
                where
                    key.bucket_id = $1 and
                    key.key = $2 and
                    key.deleted_at is null
                ",
                &[&bucket_id, &key],
            )
            .await
            .context(function_name!())?;

        Ok(row.map(|r| ArchiveObject {
            object_id: r.get("object_id"),
            kek_id: r.get("kek_id"),
            kek_alias: r.get("alias"),
            chunk_strategy: r.get("chunk_strategy"),
            redundancy_strategy: r.get("redundancy_strategy"),
            nonce_prefix: r.get("nonce_prefix"),
            // size_bytes: r.get("size_bytes"),
            encrypted_dek: r.get("encrypted_dek"),
            dek_nonce: r.get("dek_nonce"),
            tek_derivation_key: r.get("tek_derivation_key"),
        }))
    }

    /// The bucket's current objects whose key starts with `key_prefix`, sorted by key, those after
    /// `after`, at most `limit` or all of them.
    #[instrument(skip(self))]
    pub async fn list_objects_with_prefix(
        &self,
        bucket_id: &str,
        key_prefix: &str,
        after: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Vec<ArchiveObjectMetadata>, AntArchiveDbError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                &objects_query(
                    "archive_key k join archive_object o on k.current_object_id = o.object_id",
                    "
                    where
                        k.bucket_id = $1 and
                        k.key like ($2 || '%') escape '\\' and
                        k.deleted_at is null and
                        ($3::text is null or k.key > $3)
                    group by o.object_id, k.key_id, kek.kek_id
                    order by k.key
                    limit $4
                    ",
                ),
                &[&bucket_id, &escape_like(key_prefix), &after, &limit],
            )
            .await
            .context(function_name!())?;

        Ok(rows.iter().map(object_metadata).collect())
    }

    /// Any object, current or not, with the key it was written under.
    #[instrument(skip(self))]
    pub async fn get_object_metadata(
        &self,
        object_id: &str,
    ) -> Result<Option<ArchiveObjectMetadata>, AntArchiveDbError> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                &objects_query(
                    "archive_object o left join archive_key k on k.key_id = o.key_id",
                    "
                    where o.object_id = $1
                    group by o.object_id, k.key_id, kek.kek_id
                    ",
                ),
                &[&object_id],
            )
            .await
            .context(function_name!())?;

        Ok(row.as_ref().map(object_metadata))
    }

    /// The object's chunks sorted by index, those after `after`, at most `limit` or all of them, each with its
    /// shards and their placements not yet purged.
    #[instrument(skip(self))]
    pub async fn list_chunks_with_placements(
        &self,
        object_id: &str,
        after: Option<i32>,
        limit: Option<i64>,
    ) -> Result<Vec<ArchiveChunk>, AntArchiveDbError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
                with page as (
                    select chunk_id, chunk_index, chunk_size_bytes, is_complete, created_at
                    from archive_chunk
                    where
                        object_id = $1 and
                        ($2::int is null or chunk_index > $2)
                    order by chunk_index
                    limit $3
                )
                select
                    page.chunk_id,
                    page.chunk_index,
                    page.chunk_size_bytes,
                    page.is_complete,
                    page.created_at,
                    s.shard_id,
                    s.shard_index,
                    s.shard_size_bytes,
                    s.shard_checksum,
                    p.placement_id,
                    p.storage_node_id,
                    n.host_id,
                    p.storage_key,
                    p.created_at as placed_at
                from page
                    left join archive_shard s on s.chunk_id = page.chunk_id
                    left join archive_placement p on
                        p.shard_id = s.shard_id and
                        p.deleted_at is null
                    left join archive_storage_node n on n.storage_node_id = p.storage_node_id
                order by page.chunk_index, s.shard_index, p.storage_node_id
                ",
                &[&object_id, &after, &limit],
            )
            .await
            .context(function_name!())?;

        // Rows come sorted by chunk, then shard, so each starts a new one or adds to the last.
        let mut chunks: Vec<ArchiveChunk> = vec![];
        for r in &rows {
            let chunk_id: String = r.get("chunk_id");
            if chunks.last().is_none_or(|c| c.chunk_id != chunk_id) {
                chunks.push(ArchiveChunk {
                    chunk_id,
                    chunk_index: r.get("chunk_index"),
                    chunk_size_bytes: r.get("chunk_size_bytes"),
                    is_complete: r.get("is_complete"),
                    created_at: r.get("created_at"),
                    shards: vec![],
                });
            }
            let chunk = chunks.last_mut().expect("pushed above");

            let Some(shard_id) = r.get::<_, Option<String>>("shard_id") else {
                continue;
            };
            if chunk.shards.last().is_none_or(|s| s.shard_id != shard_id) {
                chunk.shards.push(ArchiveShard {
                    shard_id,
                    shard_index: r.get("shard_index"),
                    shard_size_bytes: r.get("shard_size_bytes"),
                    shard_checksum: r.get("shard_checksum"),
                    placements: vec![],
                });
            }
            let shard = chunk.shards.last_mut().expect("pushed above");

            if let Some(placement_id) = r.get::<_, Option<String>>("placement_id") {
                shard.placements.push(PlacementOnNode {
                    placement_id,
                    storage_node_id: r.get("storage_node_id"),
                    host_id: r.get("host_id"),
                    storage_key: r.get("storage_key"),
                    created_at: r.get("placed_at"),
                });
            }
        }

        Ok(chunks)
    }

    #[instrument(skip(self))]
    pub async fn list_chunks_for_object(
        &self,
        object_id: &str,
    ) -> Result<Vec<ObjectChunk>, AntArchiveDbError> {
        let chunks = self
            .pool
            .get()
            .await?
            .query(
                "
            select chunk_id, chunk_index
            from archive_chunk
            where
                object_id = $1
            ",
                &[&object_id],
            )
            .await
            .context(function_name!())?
            .into_iter()
            .map(|r| ObjectChunk {
                chunk_id: r.get("chunk_id"),
                chunk_idx: r.get("chunk_index"),
            })
            .collect();

        Ok(chunks)
    }

    /// Get the places where a given chunk is stored.
    #[instrument(skip(self))]
    pub async fn list_chunk_shard_placements(
        &self,
        chunk_id: &str,
    ) -> Result<Vec<ShardPlacement>, AntArchiveDbError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
                select s.shard_id, p.storage_node_id, p.storage_key, s.shard_index, s.shard_checksum
                from archive_placement p
                    join archive_shard s on p.shard_id = s.shard_id
                where
                    s.chunk_id = $1
                order by s.shard_index asc
                ",
                &[&chunk_id],
            )
            .await
            .context(function_name!())?;

        Ok(rows
            .iter()
            .map(|r| ShardPlacement {
                shard_id: r.get("shard_id"),
                shard_idx: r.get("shard_index"),
                storage_node_id: r.get("storage_node_id"),
                storage_key: r.get("storage_key"),
                checksum: r.get("shard_checksum"),
            })
            .collect())
    }

    /// During the lifecycle of an object, it starts PENDING before the
    /// bytes of the object are on all required nodes, then it can be closed.
    ///
    /// Also inserts a archive_key entry if there isn't already one.
    /// Must be closed with `complete_pending_object`.
    ///
    /// Returns (key_id, object_id)
    #[instrument(skip(self))]
    pub async fn insert_pending_object(
        &self,
        bucket_id: &str,
        kek_id: &str,
        key: &str,

        chunk_strategy: &str,
        redundancy_strategy: &str,

        encrypted_dek: &[u8],
        dek_nonce: &[u8],
        nonce_prefix: &[u8],
        tek_derivation_key: &[u8],
    ) -> Result<(String, String), AntArchiveDbError> {
        let mut con = self.pool.get().await?;
        let tx = con.transaction().await.context(function_name!())?;

        // Uploads creating the same key at once each get it: an insert that conflicts waits for the
        // other's to commit, so the select after it sees that key.
        let inserted: Option<String> = tx
            .query_opt(
                "
                insert into archive_key
                    (bucket_id, key)
                values
                    ($1, $2)
                on conflict (bucket_id, key) do nothing
                returning key_id
                ",
                &[&bucket_id, &key],
            )
            .await
            .context(format!("{}: write-key", function_name!()))?
            .map(|r| r.get("key_id"));

        let key_id: String = match inserted {
            Some(key_id) => key_id,
            None => tx
                .query_one(
                    "
                    select key_id
                    from archive_key
                    where
                        bucket_id = $1 and
                        key = $2
                    ",
                    &[&bucket_id, &key],
                )
                .await
                .context(format!("{}: get-key", function_name!()))?
                .get("key_id"),
        };

        let object_id = tx
            .query_one(
                "
                insert into archive_object (
                    bucket_id,
                    kek_id,
                    key_id,
                    key,
                    encrypted_dek,
                    dek_nonce,
                    tek_derivation_key,
                    chunk_strategy,
                    redundancy_strategy,
                    nonce_prefix
                )
                values
                    ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                returning object_id
                ",
                &[
                    &bucket_id,
                    &kek_id,
                    &key_id,
                    &key,
                    &encrypted_dek,
                    &dek_nonce,
                    &tek_derivation_key,
                    &chunk_strategy,
                    &redundancy_strategy,
                    &nonce_prefix,
                ],
            )
            .await
            .context(format!("{}: write-obj", function_name!()))?
            .get("object_id");

        tx.commit().await.context(function_name!())?;

        Ok((key_id, object_id))
    }

    /// After `upsert_pending_object`, close the object. Also sets its version as "current version" for that key.
    #[instrument(skip(self))]
    pub async fn complete_pending_object(
        &self,
        object_id: &str,
        key_id: &str,
    ) -> Result<(), AntArchiveDbError> {
        let mut con = self.pool.get().await?;
        let tx = con.transaction().await.context(function_name!())?;

        // The version being replaced becomes deletable from now, which starts its grace period.
        tx.execute(
            "
        update archive_object
        set deleted_at = now()
        where
            object_id = (select current_object_id from archive_key where key_id = $2) and
            object_id != $1 and
            deleted_at is null
        ",
            &[&object_id, &key_id],
        )
        .await
        .context(function_name!())?;

        tx.execute(
            "
        update archive_key
        set
            current_object_id = $1,
            deleted_at = null,
            updated_at = now()
        where key_id = $2
        ",
            &[&object_id, &key_id],
        )
        .await
        .context(function_name!())?;

        // Its placements count for its room from now.
        tx.execute(
            "delete from archive_reservation where object_id = $1",
            &[&object_id],
        )
        .await
        .context(function_name!())?;

        tx.commit().await.context(function_name!())?;

        Ok(())
    }

    /// Reserves `bytes` for `object_id` on `count` storage nodes: `forced` whether or not it has
    /// room, then the first of `candidates`, in their order, with room. None, reserving nothing,
    /// when fewer have room. The candidates are locked until the reservations commit, so uploads
    /// placed at the same time, by any ant-archive instance, each count the others' reservations.
    #[instrument(skip(self))]
    pub async fn reserve_storage(
        &self,
        object_id: &str,
        candidates: &[String],
        forced: Option<&str>,
        count: usize,
        bytes: i64,
    ) -> Result<Option<Vec<String>>, AntArchiveDbError> {
        let mut con = self.pool.get().await?;
        let tx = con.transaction().await.context(function_name!())?;

        // In one order for every upload, so two never wait on each other's locks.
        tx.execute(
            "
            select storage_node_id
            from archive_storage_node
            where storage_node_id = any($1)
            order by storage_node_id
            for update
            ",
            &[&candidates],
        )
        .await
        .context(function_name!())?;

        let nodes: HashMap<String, ArchiveStorageNode> = tx
            .query(
                &storage_nodes_query("n.storage_node_id = any($1)"),
                &[&candidates],
            )
            .await
            .context(function_name!())?
            .iter()
            .map(storage_node)
            .map(|n| (n.storage_node_id.clone(), n))
            .collect();

        let mut reserved: Vec<String> = forced
            .filter(|f| nodes.contains_key(*f))
            .map(|f| vec![f.to_string()])
            .unwrap_or_default();
        for id in candidates {
            if reserved.len() >= count {
                break;
            }
            if reserved.contains(id) {
                continue;
            }
            let Some(node) = nodes.get(id) else {
                continue;
            };
            if node.used_bytes + bytes <= node.capacity_bytes {
                reserved.push(id.clone());
            } else {
                debug!(
                    "{id} has no room for {bytes} bytes: {} of {} used",
                    node.used_bytes, node.capacity_bytes
                );
            }
        }
        if reserved.len() < count {
            return Ok(None);
        }

        for id in &reserved {
            tx.execute(
                "
                insert into archive_reservation (object_id, storage_node_id, reserved_bytes)
                values ($1, $2, $3)
                ",
                &[&object_id, id, &bytes],
            )
            .await
            .context(function_name!())?;
        }

        tx.commit().await.context(function_name!())?;
        Ok(Some(reserved))
    }

    /// Frees the room `object_id` holds on a node it stopped placing on, like one that failed. Its
    /// shards already there still count.
    #[instrument(skip(self))]
    pub async fn release_reservation(
        &self,
        object_id: &str,
        storage_node_id: &str,
    ) -> Result<(), AntArchiveDbError> {
        self.pool
            .get()
            .await?
            .execute(
                "delete from archive_reservation where object_id = $1 and storage_node_id = $2",
                &[&object_id, &storage_node_id],
            )
            .await
            .context(function_name!())?;

        Ok(())
    }

    /// During the lifecycle of a single chunk (of an object), it starts PENDING
    /// before being completed (after nodes have confirmed). Then can be closed.
    ///
    /// Returns chunk_id
    #[instrument(skip(self))]
    pub async fn upsert_pending_chunk(
        &self,
        object_id: &str,
        chunk_index: i32,
        chunk_size_bytes: i32,
    ) -> Result<String, AntArchiveDbError> {
        let mut con = self.pool.get().await?;
        let tx = con.transaction().await.context(function_name!())?;

        let chunk_id = tx
            .query_one(
                "
                insert into archive_chunk (
                    object_id,
                    chunk_index,
                    chunk_size_bytes
                )
                values
                    ($1, $2, $3)
                returning chunk_id
                ",
                &[&object_id, &chunk_index, &chunk_size_bytes],
            )
            .await
            .context(function_name!())?
            .get("chunk_id");

        tx.commit().await.context(function_name!())?;

        Ok(chunk_id)
    }

    /// After `upsert_pending_chunk`
    #[instrument(skip(self))]
    pub async fn complete_pending_chunk(&self, chunk_id: &str) -> Result<(), AntArchiveDbError> {
        let mut con = self.pool.get().await?;
        let tx = con.transaction().await.context(function_name!())?;

        tx.execute(
            "
        update archive_chunk
        set is_complete = true
        where chunk_id = $1
        ",
            &[&chunk_id],
        )
        .await
        .context(function_name!())?;

        tx.commit().await.context(function_name!())?;

        Ok(())
    }

    /// Create or update a shard's bytes on a single storage node
    #[instrument(skip(self))]
    pub async fn upsert_shard_placement(
        &self,
        chunk_id: &str,
        shard_idx: i32,
        storage_node_id: &str,
        storage_key: &str,
        shard_size: i64,
        checksum: &[u8],
    ) -> Result<(), AntArchiveDbError> {
        let mut con = self.pool.get().await?;
        let tx = con.transaction().await.context(function_name!())?;

        let shard_id: String = tx
            .query_one(
                "
            insert into archive_shard
                (chunk_id, shard_size_bytes, shard_index, shard_checksum)
            values
                ($1, $2, $3, $4)
            on conflict (chunk_id, shard_index)
            do update set
                shard_size_bytes = excluded.shard_size_bytes,
                shard_checksum = excluded.shard_checksum,
                updated_at = now()
            returning shard_id
            ",
                &[&chunk_id, &shard_size, &shard_idx, &checksum],
            )
            .await
            .context(function_name!())?
            .get("shard_id");

        tx.execute(
            "
            insert into archive_placement
                (shard_id, storage_node_id, storage_key)
            values
                ($1, $2, $3)
            on conflict (shard_id, storage_node_id)
            do update set
                storage_key = excluded.storage_key,
                updated_at = now()
            ",
            &[&shard_id, &storage_node_id, &storage_key],
        )
        .await
        .context(function_name!())?;

        tx.commit().await.context(function_name!())?;

        Ok(())
    }

    #[instrument(skip(self))]
    pub async fn register_kek(&self, alias: &str) -> Result<String, AntArchiveDbError> {
        let kek_id = self
            .pool
            .get()
            .await?
            .query_one(
                "
                insert into archive_kek_version
                    (alias, is_active)
                values
                    ($1, true)
                returning kek_id
                ",
                &[&alias],
            )
            .await
            .context(function_name!())?
            .get("kek_id");

        Ok(kek_id)
    }

    #[instrument(skip(self))]
    pub async fn register_storage_node(
        &self,
        storage_node_id: &str,
        host_id: &str,
        capacity_bytes: i64,
        protocol: &str,
    ) -> Result<(), AntArchiveDbError> {
        self.pool
            .get()
            .await?
            .execute(
                "
                insert into archive_storage_node
                    (storage_node_id, host_id, capacity_bytes, protocol, is_active)
                values
                    ($1, $2, $3, $4, true)
                ",
                &[&storage_node_id, &host_id, &capacity_bytes, &protocol],
            )
            .await
            .context(function_name!())?;
        Ok(())
    }

    #[instrument(skip(self))]
    pub async fn create_client(
        &self,
        name: &str,
        token: &str,
    ) -> Result<String, AntArchiveDbError> {
        let token_hash = ant_library::crypto::make_token_hash(token);

        let client_id = self
            .pool
            .get()
            .await?
            .query_one(
                "
                insert into archive_client
                    (client_name, token_hash)
                values
                    ($1, $2)
                returning client_id
                ",
                &[&name, &token_hash],
            )
            .await
            .context(function_name!())?
            .get("client_id");

        Ok(client_id)
    }

    #[instrument(skip(self))]
    pub async fn create_bucket(
        &self,
        bucket_id: &str,
        client_id: &str,
        is_default: bool,
        read_policy: &str,
    ) -> Result<(), AntArchiveDbError> {
        self.pool
            .get()
            .await?
            .execute(
                "
                insert into archive_bucket
                    (bucket_id, client_id, is_default, read_policy)
                values
                    ($1, $2, $3, $4)
                ",
                &[&bucket_id, &client_id, &is_default, &read_policy],
            )
            .await
            .context(function_name!())?;
        Ok(())
    }

    /// Sorted by bucket_id: the client's own, or every bucket without one, those after `after`, at
    /// most `limit` or all of them.
    #[instrument(skip(self))]
    pub async fn list_buckets(
        &self,
        client_id: Option<&str>,
        after: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Vec<ArchiveBucket>, AntArchiveDbError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
                select bucket_id, client_id, read_policy::text
                from archive_bucket
                where
                    ($1::text is null or client_id = $1) and
                    ($2::text is null or bucket_id > $2)
                order by bucket_id
                limit $3
                ",
                &[&client_id, &after, &limit],
            )
            .await
            .context(function_name!())?;

        Ok(rows
            .iter()
            .map(|r| ArchiveBucket {
                bucket_id: r.get("bucket_id"),
                client_id: r.get("client_id"),
                read_policy: r.get("read_policy"),
            })
            .collect())
    }

    /// Returns Some(String) if there was a previous object there.
    #[instrument(skip(self))]
    pub async fn soft_delete_key(
        &self,
        bucket_id: &str,
        key: &str,
    ) -> Result<Option<String>, AntArchiveDbError> {
        let previous_object_id = self
            .pool
            .get()
            .await?
            .query_opt(
                "
                with previous as (
                    select current_object_id
                    from archive_key
                    where
                        bucket_id = $1 and
                        key = $2 and
                        deleted_at is null
                )
                update archive_key
                set
                    current_object_id = null,
                    deleted_at = now()
                from previous
                where
                    archive_key.bucket_id = $1 and
                    archive_key.key = $2 and
                    archive_key.deleted_at is null
                returning previous.current_object_id as previous_object_id
                ",
                &[&bucket_id, &key],
            )
            .await
            .context(function_name!())?
            .and_then(|r| r.get::<_, Option<String>>("previous_object_id"));

        // The object becomes deletable from now, which starts its grace period.
        if let Some(object_id) = &previous_object_id {
            self.pool
                .get()
                .await?
                .execute(
                    "
                    update archive_object
                    set deleted_at = now()
                    where object_id = $1 and deleted_at is null
                    ",
                    &[object_id],
                )
                .await
                .context(function_name!())?;
        }

        Ok(previous_object_id)
    }

    /// The latest change made by clients: keys and objects created, overwritten or deleted.
    /// Vacuuming deletes rows and sets none of these, so it doesn't count as activity: a pass
    /// that deletes the newest row makes only the next pass run, which deletes nothing.
    #[instrument(skip(self))]
    pub async fn last_activity(&self) -> Result<Option<DateTime<Utc>>, AntArchiveDbError> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "
                select greatest(
                    (select max(greatest(created_at, updated_at, deleted_at)) from archive_key),
                    (select max(greatest(created_at, updated_at, deleted_at)) from archive_object),
                    (select max(greatest(created_at, updated_at)) from archive_placement)
                ) as last_activity
                ",
                &[],
            )
            .await
            .context(function_name!())?;

        Ok(row.get("last_activity"))
    }

    /// Placements not yet purged, of objects that no key points to: deleted keys, overwritten
    /// versions and abandoned uploads. An object's grace period runs from the last time it was
    /// touched, so an upload in progress keeps pushing it back with each shard it places.
    #[instrument(skip(self))]
    pub async fn list_unreferenced_placements(
        &self,
        grace_seconds: i64,
    ) -> Result<Vec<UnreferencedPlacement>, AntArchiveDbError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
                with unreferenced as (
                    select
                        o.object_id,
                        greatest(
                            o.created_at,
                            o.updated_at,
                            o.deleted_at,
                            max(p.created_at),
                            max(p.updated_at)
                        ) as last_touched
                    from archive_object o
                        left join archive_chunk c on c.object_id = o.object_id
                        left join archive_shard s on s.chunk_id = c.chunk_id
                        left join archive_placement p on p.shard_id = s.shard_id
                    where not exists (
                        select 1 from archive_key k where k.current_object_id = o.object_id
                    )
                    group by o.object_id
                )
                select
                    p.placement_id,
                    p.storage_node_id,
                    p.storage_key,
                    u.last_touched < now() - ($1::bigint * interval '1 second') as due
                from unreferenced u
                    join archive_chunk c on c.object_id = u.object_id
                    join archive_shard s on s.chunk_id = c.chunk_id
                    join archive_placement p on p.shard_id = s.shard_id
                where p.deleted_at is null
                ",
                &[&grace_seconds],
            )
            .await
            .context(function_name!())?;

        Ok(rows
            .into_iter()
            .map(|r| UnreferencedPlacement {
                placement_id: r.get("placement_id"),
                storage_node_id: r.get("storage_node_id"),
                storage_key: r.get("storage_key"),
                due: r.get("due"),
            })
            .collect())
    }

    /// Returns None if another holder's lease hasn't expired. Re-acquiring a lease you already
    /// hold extends it.
    #[instrument(skip(self))]
    pub async fn acquire_job_lease(
        &self,
        job_id: &str,
        holder: &str,
        lease_seconds: i64,
    ) -> Result<Option<JobLease>, AntArchiveDbError> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "
                update archive_job
                set
                    lease_holder = $2,
                    lease_expires_at = now() + ($3::bigint * interval '1 second'),
                    updated_at = now()
                where
                    job_id = $1 and (
                        lease_holder is null or
                        lease_holder = $2 or
                        lease_expires_at <= now()
                    )
                returning last_activity, last_run_clean
                ",
                &[&job_id, &holder, &lease_seconds],
            )
            .await
            .context(function_name!())?;

        Ok(row.map(|r| JobLease {
            last_activity: r.get("last_activity"),
            last_run_clean: r.get("last_run_clean"),
        }))
    }

    /// Records what this run saw and frees the lease. Does nothing if `holder` lost the lease.
    #[instrument(skip(self))]
    pub async fn release_job_lease(
        &self,
        job_id: &str,
        holder: &str,
        last_activity: Option<DateTime<Utc>>,
        last_run_clean: bool,
    ) -> Result<(), AntArchiveDbError> {
        self.pool
            .get()
            .await?
            .execute(
                "
                update archive_job
                set
                    lease_holder = null,
                    lease_expires_at = null,
                    last_activity = $3,
                    last_run_clean = $4,
                    updated_at = now()
                where
                    job_id = $1 and
                    lease_holder = $2
                ",
                &[&job_id, &holder, &last_activity, &last_run_clean],
            )
            .await
            .context(function_name!())?;

        Ok(())
    }

    /// After its blob is gone from the storage node.
    #[instrument(skip(self))]
    pub async fn delete_placement(&self, placement_id: &str) -> Result<(), AntArchiveDbError> {
        self.pool
            .get()
            .await?
            .execute(
                "delete from archive_placement where placement_id = $1",
                &[&placement_id],
            )
            .await
            .context(function_name!())?;

        Ok(())
    }

    /// Deletes what's left of objects that no key points to and nothing is placed of, last touched
    /// longer than `grace_seconds` ago: their shards, chunks and the objects, then deleted keys no
    /// object names. And placements a vacuum only marked deleted, before it deleted them. Returns
    /// the rows deleted.
    #[instrument(skip(self))]
    pub async fn delete_purged_rows(&self, grace_seconds: i64) -> Result<u64, AntArchiveDbError> {
        let mut con = self.pool.get().await?;
        let tx = con.transaction().await.context(function_name!())?;

        let mut deleted = tx
            .execute(
                "delete from archive_placement where deleted_at is not null",
                &[],
            )
            .await
            .context(function_name!())?;

        // An upload in progress touches its object, chunks or shards before it places them.
        tx.execute(
            "
            create temporary table purged on commit drop as
            select o.object_id
            from archive_object o
            where
                not exists (
                    select 1 from archive_key k where k.current_object_id = o.object_id
                ) and
                not exists (
                    select 1
                    from archive_chunk c
                        join archive_shard s on s.chunk_id = c.chunk_id
                        join archive_placement p on p.shard_id = s.shard_id
                    where c.object_id = o.object_id
                ) and
                greatest(
                    o.created_at,
                    o.updated_at,
                    o.deleted_at,
                    (
                        select max(greatest(c.created_at, c.updated_at))
                        from archive_chunk c
                        where c.object_id = o.object_id
                    ),
                    (
                        select max(greatest(s.created_at, s.updated_at))
                        from archive_chunk c
                            join archive_shard s on s.chunk_id = c.chunk_id
                        where c.object_id = o.object_id
                    )
                ) < now() - ($1::bigint * interval '1 second')
            ",
            &[&grace_seconds],
        )
        .await
        .context(function_name!())?;

        for statement in [
            "
            delete from archive_shard s
            using archive_chunk c, purged
            where s.chunk_id = c.chunk_id and c.object_id = purged.object_id
            ",
            "delete from archive_chunk c using purged where c.object_id = purged.object_id",
            "delete from archive_reservation r using purged where r.object_id = purged.object_id",
            "delete from archive_object o using purged where o.object_id = purged.object_id",
            "
            delete from archive_key k
            where
                k.deleted_at is not null and
                k.current_object_id is null and
                not exists (select 1 from archive_object o where o.key_id = k.key_id)
            ",
        ] {
            deleted += tx.execute(statement, &[]).await.context(function_name!())?;
        }

        tx.commit().await.context(function_name!())?;
        Ok(deleted)
    }

    /// Storage keys of every placement on the node that hasn't been purged, referenced or not.
    #[instrument(skip(self))]
    pub async fn list_storage_keys_on_node(
        &self,
        storage_node_id: &str,
    ) -> Result<Vec<String>, AntArchiveDbError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
                select storage_key
                from archive_placement
                where
                    storage_node_id = $1 and
                    deleted_at is null
                ",
                &[&storage_node_id],
            )
            .await
            .context(function_name!())?;

        Ok(rows.into_iter().map(|r| r.get("storage_key")).collect())
    }
}

/// Escapes `LIKE`'s wildcards so that `s` only matches itself. Pair with `escape '\'`.
fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}
