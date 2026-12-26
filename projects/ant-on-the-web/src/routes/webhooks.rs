use ant_library::routes::Routes;
use ant_library::secret::{format::Text, load_secret};
use axum::{
    body::Bytes,
    extract::{OriginalUri, State},
    http::{
        header::{HeaderName, CONTENT_TYPE, HOST},
        HeaderMap, HeaderValue, StatusCode,
    },
    response::{IntoResponse, Response},
    routing::post,
    Json,
};
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use serde_json::json;
use stripe::{EventObject, EventType, IssuingAuthorization, Webhook};
use tracing::debug;

use crate::{
    err::AntOnTheWebError,
    state::{ApiRoutes, ApiState, InnerApiState},
};

const STRIPE_API_VERSION: &str = "2025-03-31.basil";

pub fn routes() -> ApiRoutes {
    Routes::new()
        .post("/stripe", post(stripe_webhook))
        .post("/twilio", post(twilio_webhook))
        .layer(axum::middleware::from_fn(
            ant_library::middleware::print_request_response,
        ))
        .layer(axum::middleware::from_fn(
            ant_library::middleware::redaction,
        ))
}

async fn stripe_webhook(headers: HeaderMap, body: Bytes) -> Result<Response, AntOnTheWebError> {
    let secret = load_secret("stripe-webhook")?.parse::<Text>()?.0;

    let sig = headers
        .get("stripe-signature")
        .and_then(|v| v.to_str().ok())
        .ok_or(AntOnTheWebError::WebhookSignatureError)?;

    let payload =
        std::str::from_utf8(&body).map_err(|_| AntOnTheWebError::WebhookSignatureError)?;

    let event = Webhook::construct_event(payload, sig, &secret)
        .map_err(|_| AntOnTheWebError::WebhookSignatureError)?;

    match event.type_ {
        EventType::IssuingAuthorizationRequest => {
            let EventObject::IssuingAuthorization(auth) = event.data.object else {
                return Ok(StatusCode::BAD_REQUEST.into_response());
            };

            let approved = decide(&auth);
            let mut resp = Json(json!({ "approved": approved })).into_response();
            resp.headers_mut().insert(
                HeaderName::from_static("stripe-version"),
                HeaderValue::from_static(STRIPE_API_VERSION),
            );
            Ok(resp)
        }

        EventType::PaymentIntentSucceeded => {
            if let EventObject::PaymentIntent(pi) = event.data.object {
                debug!(id = %pi.id, "payment_intent.succeeded");
            }
            Ok(StatusCode::OK.into_response())
        }

        other => {
            debug!(?other, "unhandled event type");
            Ok(StatusCode::OK.into_response())
        }
    }
}

fn decide(_auth: &IssuingAuthorization) -> bool {
    true
}

/// An empty TwiML response, so Twilio sends nothing back to whoever texted.
const EMPTY_TWIML: &str = r#"<?xml version="1.0" encoding="UTF-8"?><Response></Response>"#;

/// Every webhook Twilio sends, a text someone sent us or what became of one we sent, saved whole
/// once its signature proves Twilio sent it.
async fn twilio_webhook(
    State(InnerApiState { dao, .. }): ApiState,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, AntOnTheWebError> {
    let signature = headers
        .get("x-twilio-signature")
        .and_then(|v| v.to_str().ok())
        .ok_or(AntOnTheWebError::WebhookSignatureError)?;
    let host = headers
        .get(HOST)
        .and_then(|v| v.to_str().ok())
        .ok_or(AntOnTheWebError::WebhookSignatureError)?;

    // Twilio signs the URL it called. Behind Cloudflare and ant-gateway that's always https, and
    // the gateway hands the host it was called with on, see ant-gateway-config's render.rs.
    let path = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
    let url = format!("https://{host}{path}");

    let fields: Vec<(String, String)> = form_urlencoded::parse(&body).into_owned().collect();
    let auth_token = load_secret("twilio_auth_token")?.parse::<Text>()?.0;
    if !twilio_signature_valid(&auth_token, &url, &fields, signature) {
        return Err(AntOnTheWebError::WebhookSignatureError);
    }

    let payload = serde_json::Value::Object(
        fields
            .into_iter()
            .map(|(name, value)| (name, serde_json::Value::String(value)))
            .collect(),
    );
    dao.twilio_webhooks.save(&payload).await?;

    Ok(([(CONTENT_TYPE, "text/xml")], EMPTY_TWIML).into_response())
}

/// Whether `signature` is Twilio's for this request: HMAC-SHA1, keyed with the account's auth
/// token, over the URL followed by each form field's name and value, sorted, in base64.
fn twilio_signature_valid(
    auth_token: &str,
    url: &str,
    fields: &[(String, String)],
    signature: &str,
) -> bool {
    let Ok(signature) = base64::engine::general_purpose::STANDARD.decode(signature) else {
        return false;
    };

    let mut sorted: Vec<&(String, String)> = fields.iter().collect();
    sorted.sort();

    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(auth_token.as_bytes())
        .expect("HMAC takes a key of any length");
    mac.update(url.as_bytes());
    for (name, value) in sorted {
        mac.update(name.as_bytes());
        mac.update(value.as_bytes());
    }
    mac.verify_slice(&signature).is_ok()
}

#[cfg(test)]
mod tests {
    use super::twilio_signature_valid;

    /// The request and signature Twilio's own helper libraries test their validators with.
    #[test]
    fn twilio_signature_valid_matches_twilios_libraries() {
        let fields = [
            ("CallSid", "CA1234567890ABCDE"),
            ("Caller", "+14158675309"),
            ("Digits", "1234"),
            ("From", "+14158675309"),
            ("To", "+18005551212"),
        ]
        .map(|(name, value)| (name.to_string(), value.to_string()));

        assert!(twilio_signature_valid(
            "12345",
            "https://mycompany.com/myapp.php?foo=1&bar=2",
            &fields,
            "RSOYDt4T1cUTdK1PDd93/VVr8B8=",
        ));
    }
}
