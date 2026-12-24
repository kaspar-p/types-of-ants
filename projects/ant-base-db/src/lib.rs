//! A database's hand: a server in a container next to the database, on the database's own image,
//! that does what needs the database's own Postgres binaries, like dumping it.

use ant_library::routes::Routes;
use axum::{extract::State, response::Response, routing::get, Router};
use http::StatusCode;
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;

use crate::{auth::Caller, state::Hand};

pub mod auth;
mod dump;
pub mod health;
pub mod metrics;
pub mod state;

/// The clients allowed to take a dump.
const DUMP_CLIENTS: [&str; 1] = ["ant-backing-it-up"];

async fn get_dump(State(hand): State<Hand>, caller: Caller) -> Result<Response, StatusCode> {
    caller.require(&DUMP_CLIENTS)?;
    dump::dump(&hand).await
}

pub fn make_routes(hand: Hand) -> Router {
    Routes::new()
        .get("/ping", get(ant_library::api_ping))
        .get("/dump", get(get_dump))
        .build()
        .with_state(hand)
        .layer(
            ServiceBuilder::new()
                .layer(ant_library::middleware::http_log_layer())
                .layer(CatchPanicLayer::custom(ant_library::middleware::catch_panic)),
        )
}
