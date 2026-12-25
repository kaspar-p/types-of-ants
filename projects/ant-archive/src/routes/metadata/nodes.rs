use ant_archive_client::{
    metadata::{ListNodesResponse, StorageNode},
    pages::PageQuery,
};
use axum::{
    Json,
    extract::{Query, State},
};
use http::HeaderMap;

use crate::{AntArchiveError, AntArchiveState, auth, pages::Page};

/// `GET /m/nodes`: every storage node, active or not, and what's placed on it.
pub async fn list_nodes(
    State(state): State<AntArchiveState>,
    auth: auth::BearerClaims,
    Query(query): Query<PageQuery>,
) -> Result<(HeaderMap, Json<ListNodesResponse>), AntArchiveError> {
    auth::require_read_all_metadata(&auth)?;

    let page = Page::<String>::paged(&query)?;
    let mut nodes = state
        .db
        .list_storage_nodes(page.after().map(String::as_str), page.limit())
        .await?;
    let headers = page.finish(&mut nodes, |n| n.storage_node_id.clone())?;

    Ok((
        headers,
        Json(ListNodesResponse {
            nodes: nodes
                .into_iter()
                .map(|n| StorageNode {
                    storage_node_id: n.storage_node_id,
                    host_id: n.host_id,
                    protocol: n.protocol,
                    is_active: n.is_active,
                    created_at: n.created_at,
                    deactivated_at: n.deactivated_at,
                    capacity_bytes: n.capacity_bytes,
                    used_bytes: n.used_bytes,
                    placements: n.placements,
                })
                .collect(),
        }),
    ))
}
