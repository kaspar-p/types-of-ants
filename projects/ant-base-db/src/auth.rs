//! Who is calling: the identity `serve_mtls` admitted, its certificate's name, and each route says
//! which of the hand's callers it serves. A hand without an identity, as in `ah dev`, serves
//! anyone, as dev's database trusts every login.

use std::convert::Infallible;

use ant_library::tls;
use axum::{extract::FromRequestParts, Extension};
use http::{request::Parts, StatusCode};
use tracing::warn;

pub enum Caller {
    Identity(String),
    /// Served without an identity.
    Anyone,
}

impl Caller {
    /// Forbidden unless the caller is named by one of `entries`, like "service.ant-backing-it-up"
    /// or "user.*". The hand's port admits only callers in its own role, so an entry needs no role.
    pub fn require(&self, entries: &[&str]) -> Result<(), StatusCode> {
        let Caller::Identity(name) = self else {
            return Ok(());
        };
        let named = |entry: &&str| {
            let prefix = entry.strip_suffix(".*").unwrap_or(entry);
            name.strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('.'))
        };
        if entries.iter().any(named) {
            Ok(())
        } else {
            warn!("ANT-ERR-187: {name} isn't allowed here");
            Err(StatusCode::FORBIDDEN)
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Caller {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Ok(
            match Option::<Extension<tls::Caller>>::from_request_parts(parts, state).await {
                Ok(Some(Extension(tls::Caller(name)))) => Caller::Identity(name),
                _ => Caller::Anyone,
            },
        )
    }
}
