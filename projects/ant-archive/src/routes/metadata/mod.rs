use axum::{Router, routing::get};
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;

use crate::AntArchiveState;

mod chunks;
pub mod list_objects;
mod nodes;
mod object;

pub fn make_routes(state: AntArchiveState) -> Router {
    use ant_library::routes::Routes;

    Routes::new()
        .get("/nodes", get(nodes::list_nodes))
        .get("/objects/{bucket_id}", get(list_objects::list_bucket))
        .get(
            "/objects/{bucket_id}/{*key}",
            get(list_objects::list_objects),
        )
        .get("/object/{object_id}", get(object::get_object_metadata))
        .get("/chunks/{object_id}", get(chunks::list_chunks))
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
