use ant_library::routes::Routes;
use axum::{
    extract::State,
    response::{IntoResponse, Response},
    routing::{delete, get, put},
    Json,
};
use hyper::StatusCode;
use serde::{Deserialize, Serialize};

use crate::{
    route::Route,
    state::{AntGatewayConfigState, RouteError},
};

impl IntoResponse for RouteError {
    fn into_response(self) -> Response {
        let status = match &self {
            RouteError::Invalid(_) => StatusCode::BAD_REQUEST,
            RouteError::Conflict(_) => StatusCode::CONFLICT,
            RouteError::Rejected(_) => StatusCode::SERVICE_UNAVAILABLE,
            RouteError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, ant_library::errors::chain(&self)).into_response()
    }
}

/// A route's identity, for removing it.
#[derive(Serialize, Deserialize)]
pub struct DeleteRouteRequest {
    pub project: String,
    pub env: String,
    pub domain: String,
}

async fn list_routes(State(state): State<AntGatewayConfigState>) -> Json<Vec<Route>> {
    Json(state.routes().await)
}

async fn put_route(
    State(state): State<AntGatewayConfigState>,
    Json(route): Json<Route>,
) -> Result<impl IntoResponse, RouteError> {
    state.put(route).await?;
    Ok((StatusCode::OK, "Route applied."))
}

async fn delete_route(
    State(state): State<AntGatewayConfigState>,
    Json(req): Json<DeleteRouteRequest>,
) -> Result<impl IntoResponse, RouteError> {
    state.delete(&req.project, &req.env, &req.domain).await?;
    Ok((StatusCode::OK, "Route deleted."))
}

pub fn routes() -> Routes<AntGatewayConfigState> {
    Routes::new()
        .get("/routes", get(list_routes))
        .put("/route", put(put_route))
        .delete("/route", delete(delete_route))
}
