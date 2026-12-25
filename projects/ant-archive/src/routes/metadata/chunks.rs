use ant_archive_client::{
    metadata::{Chunk, ListChunksResponse, Placement, Shard},
    pages::PageQuery,
};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use http::HeaderMap;

use crate::{AntArchiveError, AntArchiveState, auth, pages::Page};

/// `GET /m/chunks/{object_id}`: the object's chunks, each shard and the nodes it's placed on.
pub async fn list_chunks(
    State(state): State<AntArchiveState>,
    auth: auth::BearerClaims,
    Path(object_id): Path<String>,
    Query(query): Query<PageQuery>,
) -> Result<(HeaderMap, Json<ListChunksResponse>), AntArchiveError> {
    auth::require_read_all_metadata(&auth)?;

    let page = Page::<i32>::paged(&query)?;
    if state.db.get_object_metadata(&object_id).await?.is_none() {
        return Err(AntArchiveError::ObjectNotFound(object_id));
    }
    let mut chunks = state
        .db
        .list_chunks_with_placements(&object_id, page.after().copied(), page.limit())
        .await?;
    let headers = page.finish(&mut chunks, |c| c.chunk_index)?;

    Ok((
        headers,
        Json(ListChunksResponse {
            chunks: chunks
                .into_iter()
                .map(|c| Chunk {
                    chunk_id: c.chunk_id,
                    chunk_index: c.chunk_index,
                    chunk_size_bytes: c.chunk_size_bytes,
                    is_complete: c.is_complete,
                    created_at: c.created_at,
                    shards: c
                        .shards
                        .into_iter()
                        .map(|s| Shard {
                            shard_id: s.shard_id,
                            shard_index: s.shard_index,
                            shard_size_bytes: s.shard_size_bytes,
                            shard_checksum: base16ct::lower::encode_string(&s.shard_checksum),
                            placements: s
                                .placements
                                .into_iter()
                                .map(|p| Placement {
                                    placement_id: p.placement_id,
                                    storage_node_id: p.storage_node_id,
                                    host_id: p.host_id,
                                    storage_key: p.storage_key,
                                    created_at: p.created_at,
                                })
                                .collect(),
                        })
                        .collect(),
                })
                .collect(),
        }),
    ))
}
