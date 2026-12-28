//! A database's hand: a server in a container next to the database, on the database's own image,
//! that does what needs the database's own Postgres binaries, like dumping it.

use ant_library::routes::Routes;
use axum::{
    extract::State,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use http::StatusCode;
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;

use crate::{auth::Caller, state::Hand};

pub mod admin;
pub mod auth;
pub mod copies;
mod dump;
pub mod health;
pub mod identity;
pub mod metrics;
pub mod query;
pub mod state;

/// The clients allowed to take a dump.
const DUMP_CLIENTS: [&str; 1] = ["ant-backing-it-up"];

/// The clients allowed to query: `ah tool db query`.
const QUERY_CLIENTS: [&str; 1] = ["ah"];

async fn get_dump(State(hand): State<Hand>, caller: Caller) -> Result<Response, StatusCode> {
    caller.require(&DUMP_CLIENTS)?;
    dump::dump(&hand).await
}

async fn post_query(
    State(hand): State<Hand>,
    caller: Caller,
    Json(req): Json<query::QueryRequest>,
) -> Response {
    if let Err(status) = caller.require(&QUERY_CLIENTS) {
        return status.into_response();
    }
    let Some(role) = &hand.query else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match query::query(&hand.database, role, &req.sql).await {
        Ok(answer) => Json(answer).into_response(),
        Err(refusal) => refusal.into_response(),
    }
}

pub fn make_routes(hand: Hand) -> Router {
    Routes::new()
        .get("/ping", get(ant_library::api_ping))
        .get("/dump", get(get_dump))
        .post("/query", post(post_query))
        .build()
        .with_state(hand)
        .layer(
            ServiceBuilder::new()
                .layer(ant_library::middleware::http_log_layer())
                .layer(CatchPanicLayer::custom(
                    ant_library::middleware::catch_panic,
                )),
        )
}
