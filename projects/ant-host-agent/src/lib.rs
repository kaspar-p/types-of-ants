pub mod client;
mod consul;
mod err;
pub mod eviction;
pub mod installation;
pub mod routes;
pub mod state;
pub mod systemd;

use ant_library::routes::Routes;
use axum::{
    routing::{get, post},
    Router,
};
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;

use crate::state::AntHostAgentState;

/// No CORS layer: ant-host-agent is only called by ant-zookeeper, never from a browser, so no web
/// page should be able to read its responses.
pub fn make_routes(state: AntHostAgentState) -> Result<Router, anyhow::Error> {
    let api: Router = Routes::new()
        .nest_routes("/service", crate::routes::service::routes())
        .nest_routes("/secret", crate::routes::secret::routes())
        .get("/ping", get(ant_library::api_ping))
        .post("/ping", post(ant_library::api_ping))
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
        );

    Ok(api)
}
