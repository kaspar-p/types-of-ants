use axum::{body::Body, extract::State, http::Request, middleware::Next, response::Response};
use http::HeaderValue;

use crate::state::InnerApiState;

pub async fn x_ant_middleware(
    State(state): State<InnerApiState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let mut res = next.run(req).await;

    if let Some(name) = state.x_ant.take() {
        let sanitized: String = name
            .chars()
            .filter(|c| ('\x20'..='\x7e').contains(c))
            .collect();

        if !sanitized.is_empty() {
            if let Ok(value) = HeaderValue::from_str(&sanitized) {
                res.headers_mut().insert("x-ant", value);
            }
        }
    }

    res
}
