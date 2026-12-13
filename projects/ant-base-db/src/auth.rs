//! Who is calling: a bearer token, hashed, looked up in the clients secret. A token names one
//! client, like ant-backing-it-up, and each route says which clients it serves.

use std::collections::HashMap;

use axum::{
    extract::{FromRef, FromRequestParts},
    response::{IntoResponse, Response},
};
use http::{header, request::Parts, StatusCode};
use tracing::warn;

use crate::state::Hand;

/// The clients a hand serves, by their token's hash.
#[derive(Clone, Debug, Default)]
pub struct Clients {
    by_token_hash: HashMap<String, String>,
}

impl Clients {
    /// One `client_id:token_hash` line per client, the hash from
    /// `ant_library::crypto::make_token_hash`. Blank lines are skipped.
    pub fn parse(contents: &str) -> Result<Self, anyhow::Error> {
        let mut by_token_hash = HashMap::new();
        for (i, line) in contents.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let (client, hash) = line
                .split_once(':')
                .ok_or_else(|| anyhow::anyhow!("line {}: not client_id:token_hash", i + 1))?;
            by_token_hash.insert(hash.to_string(), client.to_string());
        }
        Ok(Self { by_token_hash })
    }

    fn client(&self, token: &str) -> Option<&str> {
        self.by_token_hash
            .get(&ant_library::crypto::make_token_hash(token))
            .map(String::as_str)
    }
}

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
        let client = hand.clients.client(token).ok_or_else(|| {
            warn!("ANT-ERR-188: unknown bearer token");
            StatusCode::UNAUTHORIZED.into_response()
        })?;

        Ok(Caller(client.to_string()))
    }
}
