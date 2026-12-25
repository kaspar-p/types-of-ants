use ant_archive_client::{
    metadata::{ListObjectsResponse, ObjectMetadata},
    pages::PageQuery,
};
use ant_archive_db::ArchiveObjectMetadata;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use http::HeaderMap;

use crate::{AntArchiveError, AntArchiveState, auth, pages::Page};

/// `GET /m/objects/{bucket_id}`: every current object in the bucket.
pub async fn list_bucket(
    State(state): State<AntArchiveState>,
    maybe_auth: Option<auth::BearerClaims>,
    Path(bucket_id): Path<String>,
    Query(query): Query<PageQuery>,
) -> Result<(HeaderMap, Json<ListObjectsResponse>), AntArchiveError> {
    list(&state, maybe_auth, &bucket_id, "", &query).await
}

/// `GET /m/objects/{bucket_id}/{*key}`: the current objects whose key starts with `key`.
pub async fn list_objects(
    State(state): State<AntArchiveState>,
    maybe_auth: Option<auth::BearerClaims>,
    Path((bucket_id, key_prefix)): Path<(String, String)>,
    Query(query): Query<PageQuery>,
) -> Result<(HeaderMap, Json<ListObjectsResponse>), AntArchiveError> {
    list(&state, maybe_auth, &bucket_id, &key_prefix, &query).await
}

async fn list(
    state: &AntArchiveState,
    maybe_auth: Option<auth::BearerClaims>,
    bucket_id: &str,
    key_prefix: &str,
    query: &PageQuery,
) -> Result<(HeaderMap, Json<ListObjectsResponse>), AntArchiveError> {
    auth::access_bucket_listing(state, maybe_auth, bucket_id, key_prefix).await?;

    let page = Page::<String>::opt_in(query)?;
    let mut objects = state
        .db
        .list_objects_with_prefix(
            bucket_id,
            key_prefix,
            page.after().map(String::as_str),
            page.limit(),
        )
        .await?;
    let headers = page.finish(&mut objects, |o| o.key.clone())?;

    Ok((
        headers,
        Json(ListObjectsResponse {
            objects: objects.into_iter().map(object_metadata).collect(),
        }),
    ))
}

pub(crate) fn object_metadata(o: ArchiveObjectMetadata) -> ObjectMetadata {
    ObjectMetadata {
        id: o.object_id,
        key: o.key,
        created_at: o.created_at,
        bucket_id: o.bucket_id,
        size_bytes: o.size_bytes,
        chunks: o.chunks,
        complete_chunks: o.complete_chunks,
        chunk_strategy: o.chunk_strategy,
        redundancy_strategy: o.redundancy_strategy,
        kek_id: o.kek_id,
        kek_alias: o.kek_alias,
        deleted_at: o.deleted_at,
    }
}
