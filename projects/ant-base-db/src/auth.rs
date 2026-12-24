//! Who is calling: a bearer token, hashed, looked up in the clients secret. A token names one
//! client, like ant-backing-it-up, and each route says which clients it serves.

use axum::{
    extract::{FromRef, FromRequestParts},
    response::{IntoResponse, Response},
};
use http::{header, request::Parts, StatusCode};
use tracing::warn;

use crate::state::Hand;

/// The client a request's bearer token names.
pub struct Caller(pub String);

impl Caller {
    /// Forbidden unless the caller is one of `clients`.
    pub fn require(&self, clients: &[&str]) -> Result<(), StatusCode> {
        if clients.contains(&self.0.as_str()) {
            Ok(())
        } else {
            warn!("ANT-ERR-187: {} isn't allowed here", self.0);
            Err(StatusCode::FORBIDDEN)
        }
    }
}

impl<S> FromRequestParts<S> for Caller
where
    Hand: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or_else(|| StatusCode::UNAUTHORIZED.into_response())?;

        let hand = Hand::from_ref(state);
        let client = hand.clients.by_password(token).ok_or_else(|| {
            warn!("ANT-ERR-188: unknown bearer token");
            StatusCode::UNAUTHORIZED.into_response()
        })?;

        Ok(Caller(client.user.clone()))
    }
}
