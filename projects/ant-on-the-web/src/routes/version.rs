use ant_library::routes::Routes;
use axum::extract::State;
use axum::{response::IntoResponse, routing::get};

use crate::state::{ApiRoutes, ApiState, InnerApiState};

async fn current_version(State(InnerApiState { version, .. }): ApiState) -> impl IntoResponse {
    version
}

pub fn routes() -> ApiRoutes {
    Routes::new().get("/version", get(current_version))
}
