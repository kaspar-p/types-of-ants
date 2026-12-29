use std::{collections::HashSet, ops::Sub};

use anyhow::Context;
use axum::{
    body::Body,
    extract::{Path, State},
    response::IntoResponse,
};
use axum_extra::{TypedHeader, headers::ContentLength};
use bytes::Bytes;
use futures::{StreamExt, stream::BoxStream};
use http::StatusCode;
use tracing::{info, warn};

use crate::{
    auth::BearerClaims,
    chunker::{self, Chunker},
    crypto,
    err::AntArchiveError,
    headers::SelectStorageNode,
    metrics::NodeLabels,
    placement::{self, Placement},
    redundancy::{
        self,
        scheme::{RedundancyScheme, Shard},
    },
    routes::objects::{kek, tek},
    state::AntArchiveState,
};

fn body_to_io_stream(body: Body) -> BoxStream<'static, std::io::Result<Bytes>> {
    Box::pin(
        body.into_data_stream()
            .map(|res| res.map_err(std::io::Error::other)),
    )
}

fn validate_key(key: &str) -> Result<(), AntArchiveError> {
    if key.is_empty() {
        return Err(AntArchiveError::BadRequest(
            "key must not be empty".to_string(),
        ));
    }
    if key.starts_with('/') {
        return Err(AntArchiveError::BadRequest(
            "key must not start with '/'".to_string(),
        ));
    }
    Ok(())
}

pub(super) async fn put_object(
    State(state): State<AntArchiveState>,
    Path((bucket_id, key)): Path<(String, String)>,
    content_length: Option<TypedHeader<ContentLength>>,
    auth: BearerClaims,
    select_node: Option<SelectStorageNode>,
    body: Body,
) -> Result<impl IntoResponse, AntArchiveError> {
    // VALIDATION
    {
        validate_key(&key)?;

        let bucket = state
            .db
            .get_bucket(&bucket_id)
            .await?
            .ok_or_else(|| AntArchiveError::BucketNotFound(bucket_id.clone()))?;

        if bucket.client_id != auth.client_id {
            return Err(AntArchiveError::BucketNotFound(bucket_id.clone()));
        }

        if let Some(selected) = &select_node {
            state
                .db
                .get_storage_node_by_node_name_or_id(&selected.0)
                .await?
                .ok_or(AntArchiveError::BadRequest(format!(
                    "No such storage node: {}",
                    selected.0
                )))?;
        }
    }

    let (kek_id, kek_alias) = state.db.get_active_kek().await?.ok_or_else(|| {
        AntArchiveError::InternalServerError(
            "ANT-ERR-105",
            Some(anyhow::anyhow!("no active KEK version")),
        )
    })?;

    // CHOOSE PARAMETERS
    let content_length = content_length.map(|h| h.0.0).unwrap_or(0);

    let chunker: Box<dyn Chunker> = Box::new(chunker::fixed_size::FixedSize::new(state.chunk_size));
    let redundancy: Box<dyn RedundancyScheme> = Box::new(
        redundancy::replication::Replication::new(state.replication_factor),
    );

    let dek = crypto::generate_random_32(state.rng.as_ref());
    let tek_derivation_key = crypto::generate_random_32(&*state.rng);
    let tek = tek::derive_tek(&tek_derivation_key)?;

    let nonce_prefix = crypto::generate_random_4(state.rng.as_ref());

    let encrypted_dek = kek::encrypt_dek(&kek::load_kek(&kek_id, kek_alias.as_deref())?, &dek)?;

    let (key_id, object_id) = state
        .db
        .insert_pending_object(
            &bucket_id,
            &kek_id,
            &key,
            chunker.id(),
            redundancy.id(),
            &encrypted_dek.dek_ciphertext,
            &encrypted_dek.dek_nonce,
            &nonce_prefix,
            &tek_derivation_key,
        )
        .await?;

    // What each node stores: one shard of every chunk.
    let bytes_per_node: usize = chunker
        .ciphertext_sizes(content_length as usize)
        .into_iter()
        .map(|chunk_size| redundancy.shard_size(chunk_size))
        .sum();

    let placements: Vec<Placement> = placement::place_group(
        &state,
        &object_id,
        bytes_per_node,
        redundancy.shard_count(),
        select_node.map(|n| n.0).as_deref(),
    )
    .await?;
    let mut object = ObjectPlacement {
        state: &state,
        object_id: &object_id,
        tek: &tek,
        bytes_per_node,
        disqualified: placements
            .iter()
            .map(|n| n.node.node_id.to_string())
            .collect(),
        placements,
    };

    // STREAM + ENCRYPT CHUNKS TO STORAGE

    // L1: Each object broken into chunks (for constant-size memory purposes). The next chunk is
    // read and encrypted while this one's shards upload, so at most two are in memory.
    let mut chunks = chunker.encrypt_stream(dek, nonce_prefix, body_to_io_stream(body));
    let mut next = chunks.next().await;
    while let Some(chunk) = next {
        let chunk = chunk.context("encryption failed")?;

        let chunk_id = state
            .db
            .upsert_pending_chunk(&object_id, chunk.index as i32, chunk.plaintext_len as i32)
            .await?;

        let shards = redundancy.shard(&chunk.ciphertext).context("shard chunk")?;

        assert_eq!(
            shards.len(),
            object.placements.len(),
            "ANT-ERR-135: Broke chunk {chunk_id} into {} shards but trying to place on {} nodes",
            shards.len(),
            object.placements.len()
        );

        // L2: Each chunk broken into shards (redundancy to distinct nodes)
        let (placed, following) = tokio::join!(
            object.place_shards(&chunk_id, chunk.index, shards),
            chunks.next()
        );
        placed?;
        next = following;

        info!("Marking chunk {chunk_id} [{}] complete.", chunk.index);
        state
            .db
            .complete_pending_chunk(&chunk_id)
            .await
            .with_context(|| format!("complete chunk {} {chunk_id}", chunk.index))?;
    }

    info!("Marking object {object_id} complete and transitioning its key version");
    state
        .db
        .complete_pending_object(&object_id, &key_id)
        .await
        .with_context(|| format!("complete object {bucket_id} {key} {object_id}"))?;

    Ok(StatusCode::CREATED)
}

/// Where an object's shards go, chunk after chunk: one node per shard, and the nodes a
/// replacement can't be, ones that failed and ones holding a shard of this object, so a chunk's
/// shards stay on distinct nodes.
struct ObjectPlacement<'a> {
    state: &'a AntArchiveState,
    object_id: &'a str,
    tek: &'a [u8; 32],
    /// What each node stores: one shard of every chunk.
    bytes_per_node: usize,
    placements: Vec<Placement>,
    disqualified: HashSet<String>,
}

impl ObjectPlacement<'_> {
    /// Puts every shard of a chunk on its node, all at once: the chunk takes as long as its
    /// slowest node. A shard whose node fails goes to a replacement, which the object's later
    /// chunks use too.
    async fn place_shards(
        &mut self,
        chunk_id: &str,
        chunk_index: u64,
        shards: Vec<Shard>,
    ) -> Result<(), AntArchiveError> {
        let mut pending: Vec<(usize, Shard)> = shards.into_iter().enumerate().collect();
        while !pending.is_empty() {
            let results = futures::future::join_all(pending.iter().map(|(i, shard)| {
                place_shard(
                    self.state,
                    self.object_id,
                    chunk_id,
                    chunk_index,
                    self.tek,
                    &self.placements[*i],
                    shard,
                )
            }))
            .await;

            let mut failed = vec![];
            for ((i, shard), result) in pending.into_iter().zip(results) {
                if let Err(e) = result {
                    warn!("Failed to PUT to node, finding replacement for [i={i}]: {e:?}",);
                    let failed_node = self.placements[i].node.node_id.to_string();
                    self.state
                        .db
                        .release_reservation(self.object_id, &failed_node)
                        .await?;
                    self.disqualified.insert(failed_node);
                    self.placements[i] = placement::find_replacement(
                        self.state,
                        self.object_id,
                        self.bytes_per_node,
                        &self.disqualified,
                    )
                    .await?;
                    // It holds a shard of this object now: another failure can't be replaced by it.
                    self.disqualified
                        .insert(self.placements[i].node.node_id.to_string());
                    failed.push((i, shard));
                }
            }
            pending = failed;
        }
        Ok(())
    }
}

/// Puts one shard on `placement`'s node and records it there.
async fn place_shard(
    state: &AntArchiveState,
    object_id: &str,
    chunk_id: &str,
    chunk_index: u64,
    tek: &[u8; 32],
    placement: &Placement,
    shard: &Shard,
) -> Result<(), AntArchiveError> {
    let shard_size = shard.data.len();
    let storage_key = format!("{object_id}-{:08}-{}", chunk_index, shard.index);

    let start = chrono::Utc::now();
    info!(
        "[inpr] [c idx={}] Placing {chunk_id} sh={} (s={shard_size}) onto {} ({})",
        chunk_index, shard.index, placement.node.host_id, placement.node.node_id
    );

    let node = NodeLabels {
        node: placement.node.host_id.clone(),
    };
    let put = placement
        .node
        .put(&storage_key, tek, shard.data.clone())
        .await;
    let end = chrono::Utc::now();
    if put.is_err() {
        state.metrics.shard_put_failures.get_or_create(&node).inc();
    }
    put.with_context(|| {
        format!(
            "{} PUT to {} ({}) for shard {} (l={})",
            chunk_id, placement.node.node_id, placement.node.host_id, shard.index, shard_size
        )
    })?;
    state
        .metrics
        .shard_put_seconds
        .get_or_create(&node)
        .observe(end.sub(start).as_seconds_f64());
    state
        .metrics
        .shard_put_bytes
        .get_or_create(&node)
        .inc_by(shard_size as u64);

    state
        .db
        .upsert_shard_placement(
            chunk_id,
            shard.index,
            &placement.node.node_id,
            &storage_key,
            shard_size as i64,
            &shard.checksum,
        )
        .await?;
    info!(
        "[done] [c idx={}] Placing {chunk_id} sh={} (s={shard_size}) onto {} ({}) [t={}ms]",
        chunk_index,
        shard.index,
        placement.node.host_id,
        placement.node.node_id,
        end.sub(start).num_milliseconds()
    );
    Ok(())
}
