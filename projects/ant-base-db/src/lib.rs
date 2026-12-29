//! A database's hand: a server in a container next to the database, on the database's own image,
//! that does what needs the database's own Postgres binaries, like dumping it.

use ant_library::{
    routes::Routes,
    tls::{Callers, Files, Mtls},
};
use anyhow::Context;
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

/// Who may take a dump.
const DUMP_CALLERS: [&str; 1] = ["service.ant-backing-it-up"];

/// Who may query: people, with `ah tool db query`.
const QUERY_CALLERS: [&str; 1] = ["user.*"];

/// Serves `router` from `listener`: over mutual TLS as `identity`, the database's, for a database
/// with one, admitting what takes dumps, people, and the hand itself, its health check; over
/// plain HTTP without one, as in `ah dev`.
pub async fn serve(
    listener: tokio::net::TcpListener,
    router: Router,
    identity: Option<Files>,
) -> Result<(), anyhow::Error> {
    let Some(files) = identity else {
        return ant_library::serve::serve(listener, router).await;
    };
    // Its name, like service.ant-data-farm.prod, says its database and role.
    let name = files.name()?;
    let (own, role) = name
        .rsplit_once('.')
        .with_context(|| format!("{name} has no role"))?;
    let callers = DUMP_CALLERS
        .iter()
        .chain(QUERY_CALLERS.iter())
        .map(|entry| entry.to_string())
        .chain([own.to_string()])
        .collect();
    let mtls = Mtls::new("ant-db-hand", files, Callers::new(callers, role));
    ant_library::serve::serve_mtls(listener, router, mtls).await
}

async fn get_dump(State(hand): State<Hand>, caller: Caller) -> Result<Response, StatusCode> {
    caller.require(&DUMP_CALLERS)?;
    dump::dump(&hand).await
}

async fn post_query(
    State(hand): State<Hand>,
    caller: Caller,
    Json(req): Json<query::QueryRequest>,
) -> Response {
    if let Err(status) = caller.require(&QUERY_CALLERS) {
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
