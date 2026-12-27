use std::sync::Arc;

use ant_data_farm::{
    users::{User, UserId},
    AntDataFarmClient, DaoTrait,
};
use ant_library::{get_mode, Mode};
use axum::extract::{FromRef, FromRequestParts, OptionalFromRequestParts};
use axum_extra::extract::cookie::{Cookie, SameSite};
use cookie::{
    time::{Duration, OffsetDateTime},
    CookieBuilder,
};
use serde::{Deserialize, Serialize};
use tower_cookies::Cookies;
use tracing::{debug, error, info, warn};

use crate::{
    err::{AntOnTheWebError, ValidationError, ValidationMessage},
    state::InnerApiState,
};

use super::{
    jwt,
    two_factor::{self, VerificationMethod},
};

/// The cookie is a secret artifact that (if correct), proves the user is who they say they are.
pub const AUTH_COOKIE_NAME: &str = "typesofants_auth";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthClaims {
    /// JWT subject, as per standard.
    pub sub: UserId,

    /// JWT expiration, Unix seconds timestamp, from the standard.
    /// Must also be u64 because the Validation tries to parse as that:
    /// https://docs.rs/jsonwebtoken/latest/src/jsonwebtoken/validation.rs.html#188
    exp: u64,

    /// Whether the user still needs to perform 2fa
    /// This is stored (signed) as a cookie in the user's browser so that the /login
    /// route can authenticate the user for some user-specific routes, but they don't
    /// yet have full access.
    /// This field being `true` means the user has yet to perform 2fa, and they should
    /// only be able to access routes to resend 2fa codes, submit 2fa codes, and logout.
    #[serde(default = "default_needs_2fa")] // backwards compat
    pub needs_2fa: bool,

    /// The user these claims are for, looked up at most once per request: every copy of one
    /// request's claims shares it, see [`request_claims`].
    #[serde(skip)]
    user: Arc<tokio::sync::OnceCell<User>>,
}

/// A request's claims once read from its cookie, so the middleware and the handler share them.
#[derive(Clone)]
enum RequestClaims {
    /// No auth cookie: a visitor who isn't logged in.
    Missing,
    /// An auth cookie that verifies as neither a login nor an API token.
    Invalid,
    Valid(AuthClaims),
}

fn default_needs_2fa() -> bool {
    true
}

impl AuthClaims {
    pub fn new(user_id: UserId) -> Self {
        AuthClaims {
            sub: user_id,
            exp: 2000000000, // may 2033, my problem then!
            needs_2fa: true,
            user: Arc::default(),
        }
    }

    pub fn two_factor_verified(user_id: UserId) -> Self {
        AuthClaims {
            needs_2fa: false,
            ..Self::new(user_id)
        }
    }
}

/// The claims of an API token, `user:token`, or None when it isn't one.
async fn try_api_token_authentication(
    state: &InnerApiState,
    cookie: &str,
) -> Result<Option<AuthClaims>, AntOnTheWebError> {
    let split: Vec<&str> = cookie.split(":").collect();
    if split.len() != 2 {
        warn!("API token not structured as user:token");
        return Ok(None);
    }

    let username: &str = split[0];
    let token: &str = split[1];

    let user = state
        .dao
        .api_tokens
        .verify_token_user(username, token)
        .await
        .map_err(|e| {
            error!("Attempting API Token validation failed: {e:#}");
            AntOnTheWebError::InternalServerError {
                id: "ANT-ERR-117",
                err: Some(e),
            }
        })?;

    match user {
        None => {
            warn!("API token not valid.");
            Ok(None)
        }
        // Two-factor verification not required for API access!
        Some(u) => Ok(Some(AuthClaims::two_factor_verified(u))),
    }
}

/// The claims of an auth cookie, a login's JWT or an API token, or None when it verifies as
/// neither.
async fn decode_jwt_cookie(
    state: &InnerApiState,
    cookie: &str,
) -> Result<Option<AuthClaims>, AntOnTheWebError> {
    match jwt::decode_jwt::<AuthClaims>(cookie) {
        Ok(claim) => Ok(Some(claim)),
        Err(e) => {
            warn!("decode jwt failed: {e:?}");
            info!("Attempting to authenticate with API tokens...");
            try_api_token_authentication(state, cookie).await
        }
    }
}

/// The request's claims, read from its auth cookie the first time they're asked for and kept in
/// the request after: the middleware and the handler get the same ones, and the same user.
async fn request_claims<S>(
    parts: &mut http::request::Parts,
    state: &S,
) -> Result<RequestClaims, AntOnTheWebError>
where
    InnerApiState: FromRef<S>,
    S: Send + Sync,
{
    if let Some(claims) = parts.extensions.get::<RequestClaims>() {
        return Ok(claims.clone());
    }
    let claims = read_claims(parts, state).await?;
    parts.extensions.insert(claims.clone());
    Ok(claims)
}

/// Reads the request's auth cookie, once per request, so an invalid one is counted once.
async fn read_claims<S>(
    parts: &mut http::request::Parts,
    state: &S,
) -> Result<RequestClaims, AntOnTheWebError>
where
    InnerApiState: FromRef<S>,
    S: Send + Sync,
{
    let cookies = Cookies::from_request_parts(parts, state)
        .await
        .map_err(|e| {
            error!("Failed to parse cookies: {:?}", e);
            return AntOnTheWebError::InternalServerError {
                id: "ANT-ERR-118",
                err: None,
            };
        })?;

    let cookie = match cookies.get(AUTH_COOKIE_NAME) {
        Some(cookie) => cookie,
        None => {
            debug!(
                "cookie had no '{}' key, no authentication",
                AUTH_COOKIE_NAME
            );
            return Ok(RequestClaims::Missing);
        }
    };

    let state = InnerApiState::from_ref(state);
    match decode_jwt_cookie(&state, cookie.value()).await? {
        Some(claims) => {
            info!("Authentication successful.");
            Ok(RequestClaims::Valid(claims))
        }
        None => {
            warn!("auth cookie verified as neither a login nor an API token");
            state.metrics.invalid_auth_tokens.inc();
            Ok(RequestClaims::Invalid)
        }
    }
}

/// Implement OptionalFromRequestParts for AuthClaims because not every API
/// needs to be strictly authenticated, it just helps if it is. For example, /api/ants/suggest
/// does not require it, but should use it if it's included.
///
/// An auth cookie that doesn't verify, like one signed with a key since replaced, is no login
/// here: a route anyone can use serves the browser holding it as anyone, so it can still see the
/// site and log in again. Routes that need a login refuse it, through [`FromRequestParts`].
impl<S> OptionalFromRequestParts<S> for AuthClaims
where
    InnerApiState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AntOnTheWebError;

    async fn from_request_parts(
        parts: &mut http::request::Parts,
        state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        match request_claims(parts, state).await? {
            RequestClaims::Valid(claims) => Ok(Some(claims)),
            RequestClaims::Missing | RequestClaims::Invalid => Ok(None),
        }
    }
}

/// Implement FromRequestParts for AuthClaims for APIs that absolutely need to be authenticated,
/// for example, /api/users/user, /api/users/logout, or other profile information. No auth cookie
/// is no login, a 401 NotLoggedIn; one that doesn't verify is a 400, counted by
/// ant_on_the_web_invalid_auth_tokens_total.
impl<S> FromRequestParts<S> for AuthClaims
where
    InnerApiState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AntOnTheWebError;

    async fn from_request_parts(
        parts: &mut http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        match request_claims(parts, state).await? {
            RequestClaims::Valid(claims) => Ok(claims),
            RequestClaims::Missing => Err(AntOnTheWebError::NotLoggedIn),
            RequestClaims::Invalid => Err(AntOnTheWebError::ValidationError(ValidationError::one(
                ValidationMessage::msg("Invalid authorization token."),
            ))),
        }
    }
}

/// This function allows any user in that has successfully signed up, but may not have performed
/// their two-factor verification. This should be used for routes required to start/finish the
/// two-factor verification flows.
///
/// Unless this is a route that deals with auth, you should use [`authenticate`].
pub async fn authenticate_weak(
    auth: &AuthClaims,
    dao: &Arc<AntDataFarmClient>,
) -> Result<User, AntOnTheWebError> {
    info!("Attempting weak authentication.");
    let user = auth
        .user
        .get_or_try_init(|| async {
            dao.users
                .get_one_by_id(&auth.sub)
                .await?
                .ok_or_else(|| AntOnTheWebError::AccessDenied(Some(auth.sub.to_string())))
        })
        .await?;
    Ok(user.clone())
}

/// Routes like POST /users/phone-number should either allow strongly auth'd users (for adding new phone numbers)
/// in all circumstances, or should allow weakly auth'd users if they are using a phone number/email that is
/// already registered under that user, or if they have no phone numbers/emails at all.
pub async fn authenticate_or_weak_matching_method(
    auth: &AuthClaims,
    dao: &AntDataFarmClient,
    attempt: &VerificationMethod,
    user: User,
) -> Result<User, AntOnTheWebError> {
    // All strong auth is also weak auth, let them in.
    if !auth.needs_2fa {
        info!("Allow STRONG auth user '{}'.", user.username);
        return Ok(user);
    }

    let verifications = two_factor::user_is_two_factor_verified(&dao, &user).await?;
    if verifications.verified.is_empty() {
        info!("Allow WEAK auth for '{}', no verifications.", user.username);
        return Ok(user);
    }

    // Allow the user in because they have weak auth and they are doing 2fa with a registered attempt
    if verifications.verified.contains(&attempt) {
        info!(
            "Allow WEAK authentication user {}:{} with verifications {:?} because attempt {:?} \
             matches",
            user.user_id, user.username, verifications, attempt
        );
        return Ok(user);
    }

    info!(
        "Rejecting user {}:{} with verifications {:?} and attempt {:?}",
        user.user_id, user.username, verifications, attempt
    );
    return Err(AntOnTheWebError::AccessDenied(Some(
        "rejecting user for bad weak matching attempt".to_string(),
    )));
}

fn upgrade_weak_auth_to_strong(auth: &AuthClaims, user: User) -> Result<User, AntOnTheWebError> {
    // We let the user in only if they don't need 2fa. This comes from AuthClaims and is signed
    // by the server's key, so we can trust that the server wrote this during /login, but it
    // never got replaced during /verification
    if auth.needs_2fa {
        return Err(AntOnTheWebError::AccessDenied(Some(
            "user is not two-factor verified".to_string(),
        )));
    } else {
        return Ok(user);
    }
}

/// Require that the claims included in the request are valid. Use this for all authenticated routes.
/// Returns an AuthError if something went wrong, either a DB error or access denial.
/// This authentication state is the final one for the user, and requires they are 2FA verified.
pub async fn authenticate(
    auth: &AuthClaims,
    dao: &Arc<AntDataFarmClient>,
) -> Result<User, AntOnTheWebError> {
    info!("Attempting authentication.");
    return upgrade_weak_auth_to_strong(&auth, authenticate_weak(&auth, &dao).await?);
}

/// Requires that the claim that the user carries belongs to a user with the admin role.
/// Stronger than authenticate(), which just requires that the caller be a valid user.
pub async fn authenticate_admin(
    auth: &AuthClaims,
    dao: &Arc<AntDataFarmClient>,
) -> Result<User, AntOnTheWebError> {
    info!("Attempting admin authentication.");
    let user = authenticate(&auth, &dao).await?;

    match user.role_name.as_str() {
        "admin" => Ok(user),
        _ => Err(AntOnTheWebError::AccessDenied(Some(format!(
            "User is not 'admin', instead '{}'",
            user.role_name
        )))),
    }
}

/// If the auth claims are present, return the user that is authenticated. If not, returns None.
/// This is different from [`optional_authenticate`] since that will return the 'nobody' user.
///
/// This function treats WEAK authentication as NO authentication. Returns AccessDenied errors if
/// the user is specified but the claims are tampered or somehow wrong.
///
/// This is used in public APIs, for private user-specific APIs default to using [`authenticate`].
pub async fn optional_strict_authenticate(
    auth: Option<&AuthClaims>,
    dao: &Arc<AntDataFarmClient>,
) -> Result<Option<User>, AntOnTheWebError> {
    return match auth.map(async |claims| {
        authenticate_weak(&claims, &dao)
            .await
            .ok()
            .and_then(|weak_user| upgrade_weak_auth_to_strong(&claims, weak_user).ok())
    }) {
        None => Ok(None),
        Some(u) => Ok(u.await),
    };
}

/// If the auth claims are present, return the user that is authenticated. If not, returns the
/// 'nobody' anonymous user.
///
/// Returns AccessDenied errors if the user is specified but the claims are tampered or somehow
/// wrong.
///
/// This is used in public APIs, for private user-specific APIs default to using [`authenticate`].
pub async fn optional_authenticate(
    auth: Option<&AuthClaims>,
    dao: &Arc<AntDataFarmClient>,
) -> Result<User, AntOnTheWebError> {
    match optional_strict_authenticate(auth, dao).await? {
        None => Ok(dao.users.get_nobody().await?),
        Some(user) => Ok(user),
    }
}

/// This function should be used to _weakly_ authenticate the user. They might be signed in
/// but they have yet to complete the 2fa flow. They should only be able to access routes
/// for submitting 2fa codes, resending them, or logging out.
pub fn make_weak_auth_cookie(user_id: UserId) -> Result<(String, Cookie<'static>), anyhow::Error> {
    debug!("Making JWT weak cookie for the browser...");
    let claims = AuthClaims::new(user_id);
    let jwt = jwt::encode_jwt(&claims)?;

    let cookie = cookie_defaults(AUTH_COOKIE_NAME, jwt.clone())
        .expires(OffsetDateTime::now_utc().saturating_add(Duration::minutes(15)))
        .build();

    Ok((jwt, cookie))
}

/// This function should be used to fully authenticate the user, after they have performed the 2fa flow
/// This cookie is a secret that should allow the user to hit every route they can, with no restrictions.
pub fn make_auth_cookie(user_id: UserId) -> Result<(String, Cookie<'static>), anyhow::Error> {
    let claims: AuthClaims = AuthClaims::two_factor_verified(user_id);
    let jwt = jwt::encode_jwt(&claims)?;

    debug!("Making JWT auth cookie for the browser...");
    let cookie = cookie_defaults(AUTH_COOKIE_NAME, jwt.clone()).build();

    Ok((jwt, cookie))
}

pub fn cookie_defaults(name: &'static str, content: String) -> CookieBuilder<'static> {
    // https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Set-Cookie
    Cookie::build((name, content.clone()))
        .secure(true)
        .http_only(true)
        .permanent()
        .path("/")
        // Lax, not Strict: a link from another site opens typesofants.org logged in. Another
        // site's POSTs, fetches and iframes still go without it.
        .same_site(match get_mode() {
            Mode::Dev => SameSite::None,
            Mode::Prod => SameSite::Lax,
        })
}
