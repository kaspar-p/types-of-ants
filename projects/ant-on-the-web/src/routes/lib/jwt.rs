use std::sync::LazyLock;

use ant_library::secret::{format::Text, load_secret};
use jsonwebtoken::{DecodingKey, EncodingKey, Header};
use serde::{de::DeserializeOwned, Serialize};
use tracing::debug;

use super::err::AntOnTheWebError;

static JWT_SECRET_KEYS: LazyLock<JwtSecretKeys> = LazyLock::new(|| {
    debug!("Initializing jwt secret...");
    let secret = load_secret("jwt")
        .expect("jwt secret")
        .parse::<Text>()
        .expect("jwt secret")
        .0;

    debug!("jwt secret initialized...");
    JwtSecretKeys::new(secret.as_bytes())
});

/// Reads the secret now, so a missing or empty one stops the server from starting. Read first by
/// a request, its panic would poison the lock, failing every request after it, even ones that
/// never touch a cookie.
pub fn load_keys() {
    LazyLock::force(&JWT_SECRET_KEYS);
}

struct JwtSecretKeys {
    pub encoding: EncodingKey,
    pub decoding: DecodingKey,
}

impl JwtSecretKeys {
    pub fn new(secret: &[u8]) -> Self {
        Self {
            encoding: EncodingKey::from_secret(secret),
            decoding: DecodingKey::from_secret(secret),
        }
    }
}

/// Create a new signed JWT containing some secret claim that the server can later verify.
pub fn encode_jwt<T: Serialize>(claims: &T) -> Result<String, anyhow::Error> {
    let jwt = jsonwebtoken::encode(&Header::default(), &claims, &JWT_SECRET_KEYS.encoding)?;
    Ok(jwt)
}

/// Decode a new JWT containing some claim that the server verified.
/// If the decoding fails, this process returns access denied.
pub fn decode_jwt<T: DeserializeOwned>(token: &str) -> Result<T, AntOnTheWebError> {
    let a = jsonwebtoken::decode(
        &token,
        &JWT_SECRET_KEYS.decoding,
        &jsonwebtoken::Validation::default(),
    )
    .map_err(|e| {
        AntOnTheWebError::AccessDenied(Some("tampered jwt: ".to_string() + &e.to_string()))
    })?;

    return Ok(a.claims);
}

/// Decode a JWT made for one audience, its `aud` claim. [`decode_jwt`] refuses any token with an
/// `aud`, so a token for an audience is good for nothing else.
pub fn decode_jwt_for_audience<T: DeserializeOwned>(
    token: &str,
    audience: &str,
) -> Result<T, AntOnTheWebError> {
    let mut validation = jsonwebtoken::Validation::default();
    validation.set_audience(&[audience]);

    let a = jsonwebtoken::decode(token, &JWT_SECRET_KEYS.decoding, &validation).map_err(|e| {
        AntOnTheWebError::AccessDenied(Some("tampered jwt: ".to_string() + &e.to_string()))
    })?;

    return Ok(a.claims);
}

#[cfg(test)]
mod test {
    use std::env::set_var;

    use chrono::{Duration, Utc};
    use serde::{Deserialize, Serialize};

    use super::{decode_jwt, encode_jwt};

    #[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
    struct Claims {
        pub sub: String,
        pub exp: i64,
    }

    #[test]
    fn inverses() {
        set_var("TYPESOFANTS_SECRET_DIR", "./tests/integration/test-secrets");

        let claims = Claims {
            sub: "sub".to_string(),
            exp: (Utc::now() + Duration::days(5)).timestamp(),
        };

        let jwt = encode_jwt(&claims).unwrap();
        let claims2: Claims = decode_jwt(&jwt).unwrap();

        assert_eq!(claims, claims2);
    }
}
