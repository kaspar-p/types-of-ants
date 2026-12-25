use axum::extract::{FromRef, FromRequestParts, OptionalFromRequestParts};
use axum_extra::{
    TypedHeader,
    headers::{Authorization, authorization::Bearer},
};
use http::request::Parts;

use ant_archive_db::ClientCapabilities;
use tracing::debug;

use crate::{err::AntArchiveError, state::AntArchiveState};

pub struct BearerClaims {
    pub client_id: String,
    pub capabilities: ClientCapabilities,
}

/// Required auth — fails with 401 if no valid bearer token is present.
impl<S> FromRequestParts<S> for BearerClaims
where
    AntArchiveState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AntArchiveError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let TypedHeader(auth) =
            <TypedHeader<Authorization<Bearer>> as FromRequestParts<S>>::from_request_parts(
                parts, state,
            )
            .await
            .map_err(|e| AntArchiveError::Unauthorized(Some(e.into())))?;

        let state = AntArchiveState::from_ref(state);
        let (client_id, capabilities) = state
            .db
            .authenticate_bearer(auth.token())
            .await
            .map_err(AntArchiveError::from)?
            .ok_or(AntArchiveError::Unauthorized(None))?;

        debug!("Client {client_id} has capabilities {capabilities:?}");
        Ok(BearerClaims {
            client_id,
            capabilities,
        })
    }
}

/// Optional auth — returns None when no bearer token is present or when the token is not
/// recognised. Silently treating an unrecognised token as no-auth is intentional: it prevents
/// private-bucket enumeration (callers cannot distinguish "bucket doesn't exist" from "you can't
/// access it").
impl<S> OptionalFromRequestParts<S> for BearerClaims
where
    AntArchiveState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AntArchiveError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        let maybe_header =
            Option::<TypedHeader<Authorization<Bearer>>>::from_request_parts(parts, state)
                .await
                .map_err(|e| AntArchiveError::from(anyhow::anyhow!("{e}")))?;

        let Some(TypedHeader(auth)) = maybe_header else {
            return Ok(None);
        };

        let state = AntArchiveState::from_ref(state);
        let maybe_result = state
            .db
            .authenticate_bearer(auth.token())
            .await
            .map_err(AntArchiveError::from)?;

        Ok(maybe_result.map(|(client_id, capabilities)| BearerClaims {
            client_id,
            capabilities,
        }))
    }
}

pub async fn access_bucket_object(
    state: &AntArchiveState,
    maybe_auth: Option<BearerClaims>,
    bucket_id: &str,
    key: &str,
) -> Result<(), AntArchiveError> {
    let bucket = state
        .db
        .get_bucket(bucket_id)
        .await?
        .ok_or_else(|| AntArchiveError::BucketNotFound(bucket_id.to_string()))?;

    match bucket.read_policy.as_str() {
        "public" => {}
        "internal" => {
            if maybe_auth.is_none() {
                return Err(AntArchiveError::BucketNotFound(bucket_id.to_string()));
            }
        }
        "private" => {
            let not_found = || AntArchiveError::ObjectNotFound(key.to_string());
            let auth = maybe_auth.ok_or_else(&not_found)?;
            if bucket.client_id != auth.client_id {
                return Err(not_found());
            }
        }
        _ => {
            return Err(AntArchiveError::InternalServerError(
                "ANT-ERR-107",
                Some(anyhow::anyhow!("unknown read policy")),
            ));
        }
    }

    Ok(())
}

/// Routes about every bucket's objects, or the storage nodes, are only for a client that can read
/// all metadata, like ant-archive-fe.
pub fn require_read_all_metadata(auth: &BearerClaims) -> Result<(), AntArchiveError> {
    if auth.capabilities.can_read_all_metadata {
        Ok(())
    } else {
        Err(AntArchiveError::Forbidden("can_read_all_metadata"))
    }
}

/// Listing a bucket's keys: whoever may read its objects, and a client that can read all
/// metadata, whatever the bucket's policy.
pub async fn access_bucket_listing(
    state: &AntArchiveState,
    maybe_auth: Option<BearerClaims>,
    bucket_id: &str,
    key_prefix: &str,
) -> Result<(), AntArchiveError> {
    match maybe_auth {
        Some(auth) if auth.capabilities.can_read_all_metadata => {
            state
                .db
                .get_bucket(bucket_id)
                .await?
                .ok_or_else(|| AntArchiveError::BucketNotFound(bucket_id.to_string()))?;
            Ok(())
        }
        maybe_auth => access_bucket_object(state, maybe_auth, bucket_id, key_prefix).await,
    }
}
