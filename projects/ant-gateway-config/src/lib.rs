pub mod api;
pub mod client;
pub mod nginx;
pub mod render;
pub mod route;
pub mod state;

use ant_library::routes::Routes;
use axum::{
    routing::{get, post},
    Router,
};
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;

use crate::state::AntGatewayConfigState;

/// Only ant-zookeeper calls this, over the LAN.
pub fn make_routes(state: AntGatewayConfigState) -> Router {
    Routes::new()
        .nest_routes("/routes", crate::api::routes())
        .get("/ping", get(ant_library::api_ping))
        .post("/ping", post(ant_library::api_ping))
        .build()
        .with_state(state)
        .layer(
            ServiceBuilder::new()
                .layer(ant_library::middleware::http_log_layer())
                .layer(CatchPanicLayer::custom(
                    ant_library::middleware::catch_panic,
                )),
        )
}
