use ant_data_farm::{ant_texts::AntText, AntDataFarmClient};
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
use chrono::{DateTime, Utc};
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use serde_json::json;
use tracing::debug;

use crate::{
    ants::{check_suggested_content, SuggestedContentLength},
    err::AntOnTheWebError,
    state::{ApiRoutes, ApiState, InnerApiState},
};

const STRIPE_API_VERSION: &str = "2025-03-31.basil";

pub fn routes() -> ApiRoutes {
    Routes::new()
        .post("/stripe", post(stripe_webhook))
        .post("/twilio", post(twilio_webhook))
}

async fn stripe_webhook(headers: HeaderMap, body: Bytes) -> Result<Response, AntOnTheWebError> {
    let secret = load_secret("stripe-webhook")?.parse::<Text>()?.0;

    let signature = headers
        .get("stripe-signature")
        .and_then(|v| v.to_str().ok())
        .ok_or(AntOnTheWebError::WebhookSignatureError)?;
    if !stripe_signature_valid(&secret, signature, &body, Utc::now().timestamp()) {
        return Err(AntOnTheWebError::WebhookSignatureError);
    }

    let event: StripeEvent =
        serde_json::from_slice(&body).map_err(|_| AntOnTheWebError::WebhookSignatureError)?;
    let object = &event.data["object"];

    match event.kind.as_str() {
        "issuing_authorization.request" => {
            if object["object"] != "issuing.authorization" {
                return Ok(StatusCode::BAD_REQUEST.into_response());
            }

            let approved = decide(object);
            let mut resp = Json(json!({ "approved": approved })).into_response();
            resp.headers_mut().insert(
                HeaderName::from_static("stripe-version"),
                HeaderValue::from_static(STRIPE_API_VERSION),
            );
            Ok(resp)
        }

        "payment_intent.succeeded" => {
            if let Some(id) = object["id"].as_str() {
                debug!(id, "payment_intent.succeeded");
            }
            Ok(StatusCode::OK.into_response())
        }

        other => {
            debug!(other, "unhandled event type");
            Ok(StatusCode::OK.into_response())
        }
    }
}

/// The part of a Stripe event every handler reads: its type, and `data.object`, the object it's
/// about, which each type reads only what it needs of.
#[derive(Deserialize)]
struct StripeEvent {
    #[serde(rename = "type")]
    kind: String,
    data: serde_json::Value,
}

/// Whether to approve an Issuing authorization, from its `issuing.authorization` object.
fn decide(_authorization: &serde_json::Value) -> bool {
    true
}

/// How far a Stripe signature's timestamp may be from now, Stripe's own libraries' default, so a
/// captured request can't be replayed later.
const STRIPE_SIGNATURE_TOLERANCE_SECONDS: i64 = 300;

/// Whether `header`, a `Stripe-Signature` like `t=<unix time>,v1=<hex>,v1=<hex>`, is Stripe's for
/// `payload` at `now`: HMAC-SHA256, keyed with the endpoint's secret, over `<t>.<payload>`. While
/// a secret is being rolled Stripe sends a `v1` for each, so any one of them matching is enough.
fn stripe_signature_valid(secret: &str, header: &str, payload: &[u8], now: i64) -> bool {
    let mut timestamp = None;
    let mut signatures = vec![];
    for (key, value) in header.split(',').filter_map(|part| part.split_once('=')) {
        match key {
            "t" => timestamp = value.parse::<i64>().ok(),
            "v1" => signatures.extend(hex::decode(value).ok()),
            _ => {}
        }
    }
    let Some(timestamp) = timestamp else {
        return false;
    };
    if (now - timestamp).abs() > STRIPE_SIGNATURE_TOLERANCE_SECONDS {
        return false;
    }

    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes())
        .expect("HMAC takes a key of any length");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(payload);
    signatures
        .iter()
        .any(|signature| mac.clone().verify_slice(signature).is_ok())
}

/// Every webhook Twilio sends, a text someone sent us or what became of one we sent, saved whole
/// once its signature proves Twilio sent it, before anything else is done with it.
async fn twilio_webhook(
    State(InnerApiState { dao, clock, .. }): ApiState,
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
            .iter()
            .map(|(name, value)| (name.clone(), serde_json::Value::String(value.clone())))
            .collect(),
    );
    dao.twilio_webhooks.save(&payload).await?;

    let messages: String = answer_text(&dao, clock.now(), &fields)
        .await?
        .iter()
        // Every answer is ours, nothing the texter wrote, so none needs escaping.
        .map(|message| format!("<Message>{message}</Message>"))
        .collect();
    let twiml = format!(r#"<?xml version="1.0" encoding="UTF-8"?><Response>{messages}</Response>"#);
    Ok(([(CONTENT_TYPE, "text/xml")], twiml).into_response())
}

/// What a number's first text is answered with first, whatever it says. Twilio's own answer to
/// HELP is this too, set in its console.
const WELCOME: &str = "typesofants.org: welcome! suggest an ant with texts containing \"ant\", \
                       STOP to stop, or HELP to repeat this. contact: ants@typesofants.org";

/// The texts to send back to a text received at `at`, in order, from its webhook's fields. One
/// that's only a delivery status has no body and gets none. A number's first text is welcomed,
/// unless it's a keyword like STOP or HELP, which Twilio answers itself.
async fn answer_text(
    dao: &AntDataFarmClient,
    at: DateTime<Utc>,
    fields: &[(String, String)],
) -> Result<Vec<String>, AntOnTheWebError> {
    let field = |name: &str| {
        fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value.as_str())
    };
    let (Some(message_sid), Some(from), Some(body)) =
        (field("MessageSid"), field("From"), field("Body"))
    else {
        return Ok(vec![]);
    };

    let mut messages = vec![];
    if field("OptOutType").is_none() && dao.twilio_webhooks.is_first_text(from, message_sid).await?
    {
        messages.push(WELCOME.to_string());
    }
    messages.extend(answer_ant(dao, at, message_sid, from, body).await?);
    Ok(messages)
}

/// What to answer a text with if it's an ant suggestion: one with "ant" anywhere in it, in any
/// case, from a user's number theirs, from any other number nobody's.
async fn answer_ant(
    dao: &AntDataFarmClient,
    at: DateTime<Utc>,
    message_sid: &str,
    from: &str,
    body: &str,
) -> Result<Option<String>, AntOnTheWebError> {
    if !body.to_lowercase().contains("ant") {
        return Ok(None);
    }

    let user = dao.users.get_one_by_phone_number(from).await?;
    let suggester = match &user {
        Some(user) => user.clone(),
        None => dao.users.get_nobody().await?,
    };
    let checked = check_suggested_content(body);
    let suggestion = checked.is_ok().then_some((body, &suggester.user_id));
    let received = dao
        .ant_texts
        .receive(message_sid, from, at, suggestion)
        .await?;

    let message = match (received, checked) {
        (AntText::Throttled, _) => return Ok(None),
        (_, Err(SuggestedContentLength::TooShort)) => "typesofants.org: ant too short!".to_string(),
        (_, Err(SuggestedContentLength::TooLong)) => "typesofants.org: ant too long!".to_string(),
        (AntText::Received(Some(ant_id)), Ok(())) if user.is_some() => {
            let number = dao.ants.get_suggestion_number(&ant_id).await?;
            format!("typesofants.org: ant #{number} submitted")
        }
        (AntText::Received(_), Ok(())) => "typesofants.org: ant submitted".to_string(),
    };
    Ok(Some(message))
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
    use hmac::{Hmac, KeyInit, Mac};

    use super::{stripe_signature_valid, twilio_signature_valid};

    const NOW: i64 = 1_700_000_000;

    /// Stripe's `v1`: HMAC-SHA256 over `<t>.<payload>`, in hex.
    fn stripe_v1(secret: &str, timestamp: i64, payload: &str) -> String {
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(format!("{timestamp}.{payload}").as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    /// While a secret is rolled, Stripe signs with the old and new one, and the endpoint may
    /// have either.
    #[test]
    fn stripe_signature_valid_with_any_of_several_v1s() {
        let header = format!(
            "t={NOW},v1={},v1={}",
            stripe_v1("old-secret", NOW, "{}"),
            stripe_v1("new-secret", NOW, "{}")
        );

        assert!(stripe_signature_valid("old-secret", &header, b"{}", NOW));
        assert!(stripe_signature_valid("new-secret", &header, b"{}", NOW));
        assert!(!stripe_signature_valid("other-secret", &header, b"{}", NOW));
    }

    /// Only `v1` is Stripe's signature scheme: a `v0` test signature proves nothing.
    #[test]
    fn stripe_signature_valid_ignores_v0() {
        let header = format!("t={NOW},v0={}", stripe_v1("secret", NOW, "{}"));

        assert!(!stripe_signature_valid("secret", &header, b"{}", NOW));
    }

    /// A timestamp further than five minutes from now, either way, is refused.
    #[test]
    fn stripe_signature_valid_within_five_minutes_of_now() {
        for (timestamp, valid) in [
            (NOW - 300, true),
            (NOW + 300, true),
            (NOW - 301, false),
            (NOW + 301, false),
        ] {
            let header = format!("t={timestamp},v1={}", stripe_v1("secret", timestamp, "{}"));

            assert_eq!(
                stripe_signature_valid("secret", &header, b"{}", NOW),
                valid,
                "{timestamp}"
            );
        }
    }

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
