use std::net::{IpAddr, Ipv6Addr};
use tower_governor::{
    key_extractor::{KeyExtractor, SmartIpKeyExtractor},
    GovernorError,
};

use crate::routes::lib::{
    auth::{AuthClaims, AUTH_COOKIE_NAME},
    jwt::decode_jwt,
};

#[derive(Clone)]
pub struct ThrottleExtractor {
    inner: SmartIpKeyExtractor,
}

#[derive(Debug, PartialEq, Eq, Hash, Clone)]
pub enum ThrottleKey {
    Ip(IpAddr),
    S(String),
}

impl ThrottleExtractor {
    pub fn new() -> Self {
        ThrottleExtractor {
            inner: SmartIpKeyExtractor,
        }
    }
}

/// We throttle based on the "smart IP" of the requester, the IP put into the X-Forwarded-For or X-Real-IP headers
/// because those get populated via the nginx gateway.
///
/// However, development doesn't go through that gateway and we still want the same properties, so if we fail to
/// find the IP, we instead have a global throttling key that everyone uses.
impl KeyExtractor for ThrottleExtractor {
    type Key = ThrottleKey;

    fn extract<T>(
        &self,
        req: &http::Request<T>,
    ) -> Result<Self::Key, tower_governor::GovernorError> {
        let k = match self.inner.extract(req) {
            Ok(r) => ThrottleKey::Ip(client_of(r)),
            Err(GovernorError::UnableToExtractKey) => ThrottleKey::S("ant-on-the-web".to_owned()),
            Err(e) => return Err(e),
        };

        Ok(k)
    }

    fn key_name(&self, key: &Self::Key) -> Option<String> {
        match key {
            ThrottleKey::Ip(k) => self.inner.key_name(k),
            ThrottleKey::S(s) => Some(s.clone()),
        }
    }

    fn name(&self) -> &'static str {
        "ant-on-the-web"
    }
}

/// The value of the request's login cookie, among all of its cookies.
fn auth_cookie<T>(req: &http::Request<T>) -> Option<String> {
    req.headers()
        .get_all(http::header::COOKIE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(cookie::Cookie::split_parse)
        .filter_map(Result::ok)
        .find(|cookie| cookie.name() == AUTH_COOKIE_NAME)
        .map(|cookie| cookie.value().to_owned())
}

/// The addresses one client can send from: an IPv4 address is one client, but a home or phone gets
/// a whole IPv6 /64 and rotates through it, so any address in it is the same client.
fn client_of(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !(u128::MAX >> 64))),
    }
}

#[derive(Clone)]
pub struct UserIdExtractor;

impl KeyExtractor for UserIdExtractor {
    type Key = String;

    fn extract<T>(
        &self,
        req: &http::Request<T>,
    ) -> Result<Self::Key, tower_governor::GovernorError> {
        let cookie = auth_cookie(req).ok_or(GovernorError::UnableToExtractKey)?;

        Ok(match decode_jwt::<AuthClaims>(&cookie) {
            Ok(claims) => claims.sub.to_string(),
            // An API token, `user:token`, which the handler verifies. Only its user is the key,
            // so the token itself is never held or traced here.
            Err(_) => format!("api-token:{}", cookie.split(':').next().unwrap_or_default()),
        })
    }

    fn key_name(&self, key: &Self::Key) -> Option<String> {
        Some(key.clone())
    }

    fn name(&self) -> &'static str {
        "user-id-extractor"
    }
}
