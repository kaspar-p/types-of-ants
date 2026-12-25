use ant_archive_client::{
    buckets::{Bucket, BucketList, Visibility},
    pages::PageQuery,
};
use axum::{
    Json, Router,
    extract::{Query, State},
    response::IntoResponse,
    routing::get,
};
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;

use crate::{auth::BearerClaims, err::AntArchiveError, pages::Page, state::AntArchiveState};

/// A bucket's `read_policy`, as ant-archive-db records it, on the wire.
fn visibility(read_policy: &str) -> Result<Visibility, AntArchiveError> {
    match read_policy {
        "public" => Ok(Visibility::Public),
        "internal" => Ok(Visibility::Internal),
        "private" => Ok(Visibility::Private),
        _ => Err(AntArchiveError::InternalServerError(
            "ANT-ERR-131",
            Some(anyhow::anyhow!("unknown read_policy: {read_policy}")),
        )),
    }
}

/// `GET /buckets`: the client's own buckets, or every bucket for a client that can read all
/// metadata.
async fn list_buckets(
    State(state): State<AntArchiveState>,
    auth: BearerClaims,
    Query(query): Query<PageQuery>,
) -> Result<impl IntoResponse, AntArchiveError> {
    let owner = (!auth.capabilities.can_read_all_metadata).then_some(auth.client_id.as_str());
    let page = Page::<String>::opt_in(&query)?;
    let mut buckets = state
        .db
        .list_buckets(owner, page.after().map(String::as_str), page.limit())
        .await?;
    let headers = page.finish(&mut buckets, |b| b.bucket_id.clone())?;

    let buckets = buckets
        .into_iter()
        .map(|b| {
            Ok(Bucket {
                visibility: visibility(&b.read_policy)?,
                bucket_id: b.bucket_id,
            })
        })
        .collect::<Result<Vec<_>, AntArchiveError>>()?;
    Ok((headers, Json(BucketList { buckets })))
}

pub fn make_routes(state: AntArchiveState) -> Router {
    use ant_library::routes::Routes;

    Routes::new()
        .get("/", get(list_buckets))
        .build()
        .with_state(state)
        .layer(
            ServiceBuilder::new()
                .layer(ant_library::middleware::http_log_layer())
                .layer(CatchPanicLayer::custom(
                    ant_library::middleware::catch_panic,
                ))
                .layer(ServiceBuilder::new().layer(axum::middleware::from_fn(
                    ant_library::middleware::print_request_response,
                ))),
        )
}
