use crate::fixture::{FixtureOptions, TestFixture};
use ant_library::secret::{format::Text, load_secret};
use ant_on_the_web::ants::{DeclineAntRequest, SuggestionRequest, SuggestionResponse};
use http::StatusCode;
use serde_json::json;

fn make_stripe_signature(payload: &str, secret: &str) -> String {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    make_stripe_signature_at(payload, secret, timestamp)
}

fn make_stripe_signature_at(payload: &str, secret: &str, timestamp: u64) -> String {
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;
    let signed_payload = format!("{}.{}", timestamp, payload);
    type HmacSha256 = Hmac<Sha256>;
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(signed_payload.as_bytes());
    let result = mac.finalize();
    format!("t={},v1={}", timestamp, hex::encode(result.into_bytes()))
}

const TEST_SECRET: &str = "test-stripe-webhook-secret";

#[tokio::test]
async fn stripe_webhook_returns_400_missing_signature() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = fixture
        .client
        .post("/api/webhooks/stripe")
        .body("{}".to_string())
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn stripe_webhook_returns_400_invalid_signature() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = fixture
        .client
        .post("/api/webhooks/stripe")
        .header("stripe-signature", "bad-value")
        .body("{}".to_string())
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

// Well-formed `t=...,v1=<64 hex>` signature signed with the wrong secret. Unlike
// `bad-value` above (which fails signature parsing), this reaches and exercises
// the HMAC verification itself.
#[tokio::test]
async fn stripe_webhook_returns_400_wrong_secret() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let payload = "{}";
    let sig = make_stripe_signature(payload, "the-wrong-secret");

    let res = fixture
        .client
        .post("/api/webhooks/stripe")
        .header("stripe-signature", sig.as_str())
        .header("content-type", "application/json")
        .body(payload.to_string())
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

// Signature computed over one body, but a different body is sent. Verifies the
// signature actually protects body integrity, not just header presence.
#[tokio::test]
async fn stripe_webhook_returns_400_tampered_body() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let signed_body = json!({ "id": "evt_signed", "object": "event" }).to_string();
    let sig = make_stripe_signature(&signed_body, TEST_SECRET);

    let tampered_body = json!({ "id": "evt_tampered", "object": "event" }).to_string();

    let res = fixture
        .client
        .post("/api/webhooks/stripe")
        .header("stripe-signature", sig.as_str())
        .header("content-type", "application/json")
        .body(tampered_body)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

// Correctly signed with the right secret, but the signature timestamp is older
// than Stripe's 5-minute tolerance, so verification must reject it (replay).
#[tokio::test]
async fn stripe_webhook_returns_400_expired_timestamp() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let payload = "{}";
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let stale_timestamp = now - 600; // 10 minutes ago, outside the 300s window
    let sig = make_stripe_signature_at(payload, TEST_SECRET, stale_timestamp);

    let res = fixture
        .client
        .post("/api/webhooks/stripe")
        .header("stripe-signature", sig.as_str())
        .header("content-type", "application/json")
        .body(payload.to_string())
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn stripe_webhook_returns_200_issuing_authorization_request() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let payload = json!({
        "id": "evt_test_auth",
        "object": "event",
        "api_version": "2025-03-31.basil",
        "type": "issuing_authorization.request",
        "created": 1700000000,
        "livemode": false,
        "pending_webhooks": 0,
        "data": {
            "object": {
                "id": "iauth_test_123",
                "object": "issuing.authorization",
                "amount": 100,
                "amount_details": null,
                "approved": false,
                "authorization_method": "online",
                "balance_transactions": [],
                "card": {
                    "id": "ic_test_123",
                    "object": "issuing.card",
                    "brand": "Visa",
                    "cancellation_reason": null,
                    "cardholder": {
                        "id": "ich_test_123",
                        "object": "issuing.cardholder",
                        "billing": {
                            "address": {
                                "city": "Anytown",
                                "country": "US",
                                "line1": "123 Main St",
                                "line2": null,
                                "postal_code": "12345",
                                "state": "CA"
                            }
                        },
                        "created": 1700000000,
                        "email": null,
                        "livemode": false,
                        "metadata": {},
                        "name": "Test Cardholder",
                        "phone_number": null,
                        "redaction": null,
                        "requirements": {
                            "disabled_reason": null,
                            "past_due": []
                        },
                        "spending_controls": {
                            "allowed_categories": null,
                            "blocked_categories": null,
                            "spending_limits": [],
                            "spending_limits_currency": null
                        },
                        "status": "active",
                        "type": "individual"
                    },
                    "created": 1700000000,
                    "currency": "usd",
                    "exp_month": 12,
                    "exp_year": 2030,
                    "financial_account": null,
                    "last4": "4242",
                    "livemode": false,
                    "metadata": {},
                    "replaced_by": null,
                    "replacement_for": null,
                    "replacement_reason": null,
                    "shipping": null,
                    "spending_controls": {
                        "allowed_categories": null,
                        "blocked_categories": null,
                        "spending_limits": [],
                        "spending_limits_currency": null
                    },
                    "status": "active",
                    "type": "virtual",
                    "wallets": null
                },
                "cardholder": null,
                "created": 1700000000,
                "currency": "usd",
                "livemode": false,
                "merchant_amount": 100,
                "merchant_currency": "usd",
                "merchant_data": {
                    "category": "computer_programming",
                    "category_code": "7372",
                    "city": "San Francisco",
                    "country": "US",
                    "name": "Test Merchant",
                    "network_id": "net_test_123",
                    "postal_code": "94107",
                    "state": "CA",
                    "terminal_id": null,
                    "url": null
                },
                "metadata": {},
                "network_data": null,
                "pending_request": null,
                "request_history": [],
                "status": "pending",
                "token": null,
                "transactions": [],
                "verification_data": {
                    "address_line1_check": "not_provided",
                    "address_postal_code_check": "not_provided",
                    "authentication_exemption": null,
                    "cvc_check": "not_provided",
                    "expiry_check": "match",
                    "three_d_secure": null
                },
                "wallet": null
            }
        }
    });

    let payload_str = serde_json::to_string(&payload).unwrap();
    let sig = make_stripe_signature(&payload_str, TEST_SECRET);

    let res = fixture
        .client
        .post("/api/webhooks/stripe")
        .header("stripe-signature", sig.as_str())
        .header("content-type", "application/json")
        .body(payload_str)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert!(
        res.headers().contains_key("stripe-version"),
        "stripe-version header should be present"
    );
    let body: serde_json::Value = res.json().await;
    assert_eq!(body, json!({ "approved": true }));
}

#[tokio::test]
async fn stripe_webhook_returns_200_payment_intent_succeeded() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let payload = json!({
        "id": "evt_test_123",
        "object": "event",
        "api_version": "2025-03-31.basil",
        "type": "payment_intent.succeeded",
        "created": 1700000000,
        "livemode": false,
        "pending_webhooks": 0,
        "data": {
            "object": {
                "id": "pi_test_123",
                "object": "payment_intent",
                "amount": 1000,
                "amount_capturable": 0,
                "amount_received": 1000,
                "capture_method": "automatic",
                "confirmation_method": "automatic",
                "created": 1700000000,
                "currency": "usd",
                "livemode": false,
                "metadata": {},
                "payment_method_types": ["card"],
                "status": "succeeded"
            }
        }
    });

    let payload_str = serde_json::to_string(&payload).unwrap();
    let sig = make_stripe_signature(&payload_str, TEST_SECRET);

    let res = fixture
        .client
        .post("/api/webhooks/stripe")
        .header("stripe-signature", sig.as_str())
        .header("content-type", "application/json")
        .body(payload_str)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn stripe_webhook_returns_200_unknown_event() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    // Use an unrecognized event type so EventType::Unknown is set.
    // The data.object must still be a known Stripe object type (we use "account"
    // which has no required fields beyond id) so EventObject deserialization succeeds.
    let payload = json!({
        "id": "evt_test_unknown",
        "object": "event",
        "api_version": "2025-03-31.basil",
        "type": "totally_unknown.event_type",
        "created": 1700000000,
        "livemode": false,
        "pending_webhooks": 0,
        "data": {
            "object": {
                "id": "acct_test_123",
                "object": "account"
            }
        }
    });

    let payload_str = serde_json::to_string(&payload).unwrap();
    let sig = make_stripe_signature(&payload_str, TEST_SECRET);

    let res = fixture
        .client
        .post("/api/webhooks/stripe")
        .header("stripe-signature", sig.as_str())
        .header("content-type", "application/json")
        .body(payload_str)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
}

/// Twilio's `X-Twilio-Signature`: HMAC-SHA1, keyed with the account's auth token, over the URL it
/// called followed by each form field's name and value, sorted by name, in base64.
fn make_twilio_signature(url: &str, params: &[(&str, &str)], auth_token: &str) -> String {
    use base64::Engine;
    use hmac::{Hmac, KeyInit, Mac};

    let mut sorted = params.to_vec();
    sorted.sort();
    let mut signed = url.to_string();
    for (name, value) in sorted {
        signed.push_str(name);
        signed.push_str(value);
    }

    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(auth_token.as_bytes()).unwrap();
    mac.update(signed.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

/// What Twilio sends when someone texts the number, with Advanced Opt-Out naming the keyword.
const TWILIO_INBOUND: [(&str, &str); 7] = [
    ("MessageSid", "SM00000000000000000000000000000001"),
    ("AccountSid", "AC00000000000000000000000000000001"),
    ("MessagingServiceSid", "MG00000000000000000000000000000001"),
    ("From", "+15555550123"),
    ("To", "+15555550100"),
    ("Body", "HELP"),
    ("OptOutType", "HELP"),
];

/// The URL Twilio is told to call, as the gateway hands its host on.
const TWILIO_HOST: &str = "www.typesofants.org";
const TWILIO_URL: &str = "https://www.typesofants.org/api/webhooks/twilio";

/// Every saved webhook's payload, oldest first.
async fn saved_twilio_webhooks(fixture: &TestFixture) -> Vec<serde_json::Value> {
    fixture
        .state
        .dao
        .pool
        .get()
        .await
        .unwrap()
        .query(
            "select payload from twilio_webhook order by created_at",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get("payload"))
        .collect()
}

async fn post_twilio(
    fixture: &TestFixture,
    host: &str,
    params: &[(&str, &str)],
    signature: Option<&str>,
) -> StatusCode {
    let mut req = fixture
        .client
        .post("/api/webhooks/twilio")
        .header("host", host)
        .form(params);
    if let Some(signature) = signature {
        req = req.header("x-twilio-signature", signature);
    }
    req.send().await.status()
}

#[tokio::test]
async fn twilio_webhook_returns_200_saves_payload() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let token = load_secret("twilio_auth_token")
        .unwrap()
        .parse::<Text>()
        .unwrap()
        .0;
    let sig = make_twilio_signature(TWILIO_URL, &TWILIO_INBOUND, &token);

    let res = fixture
        .client
        .post("/api/webhooks/twilio")
        .header("host", TWILIO_HOST)
        .header("x-twilio-signature", &sig)
        .form(&TWILIO_INBOUND)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["content-type"], "text/xml");
    // An empty TwiML response, so Twilio sends no reply of its own.
    assert_eq!(
        res.text().await,
        r#"<?xml version="1.0" encoding="UTF-8"?><Response></Response>"#
    );
    assert_eq!(
        saved_twilio_webhooks(&fixture).await,
        vec![json!({
            "MessageSid": "SM00000000000000000000000000000001",
            "AccountSid": "AC00000000000000000000000000000001",
            "MessagingServiceSid": "MG00000000000000000000000000000001",
            "From": "+15555550123",
            "To": "+15555550100",
            "Body": "HELP",
            "OptOutType": "HELP",
        })]
    );
}

#[tokio::test]
async fn twilio_webhook_returns_400_missing_signature() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let status = post_twilio(&fixture, TWILIO_HOST, &TWILIO_INBOUND, None).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        saved_twilio_webhooks(&fixture).await,
        Vec::<serde_json::Value>::new()
    );
}

#[tokio::test]
async fn twilio_webhook_returns_400_wrong_auth_token() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let sig = make_twilio_signature(TWILIO_URL, &TWILIO_INBOUND, "the-wrong-token");

    let status = post_twilio(&fixture, TWILIO_HOST, &TWILIO_INBOUND, Some(&sig)).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        saved_twilio_webhooks(&fixture).await,
        Vec::<serde_json::Value>::new()
    );
}

// Signed over one body, another sent: the signature covers every field, not just its presence.
#[tokio::test]
async fn twilio_webhook_returns_400_tampered_body() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let token = load_secret("twilio_auth_token")
        .unwrap()
        .parse::<Text>()
        .unwrap()
        .0;
    let sig = make_twilio_signature(TWILIO_URL, &TWILIO_INBOUND, &token);
    let mut tampered = TWILIO_INBOUND;
    tampered[5] = ("Body", "STOP");

    let status = post_twilio(&fixture, TWILIO_HOST, &tampered, Some(&sig)).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        saved_twilio_webhooks(&fixture).await,
        Vec::<serde_json::Value>::new()
    );
}

// Signed for www, sent to beta: the signature covers the URL Twilio called.
#[tokio::test]
async fn twilio_webhook_returns_400_signed_for_another_host() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let token = load_secret("twilio_auth_token")
        .unwrap()
        .parse::<Text>()
        .unwrap()
        .0;
    let sig = make_twilio_signature(TWILIO_URL, &TWILIO_INBOUND, &token);

    let status = post_twilio(
        &fixture,
        "beta.typesofants.org",
        &TWILIO_INBOUND,
        Some(&sig),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        saved_twilio_webhooks(&fixture).await,
        Vec::<serde_json::Value>::new()
    );
}

/// Texts the number as `from`, signed as Twilio signs, and returns the TwiML Twilio is answered.
async fn text(fixture: &TestFixture, message_sid: &str, from: &str, body: &str) -> String {
    send(fixture, &inbound(message_sid, from, body)).await
}

/// Texts an opt-out keyword, which Twilio names in `OptOutType` and answers itself.
async fn text_keyword(
    fixture: &TestFixture,
    message_sid: &str,
    from: &str,
    keyword: &str,
) -> String {
    let mut params = inbound(message_sid, from, keyword).to_vec();
    params.push(("OptOutType", keyword));
    send(fixture, &params).await
}

fn inbound<'a>(message_sid: &'a str, from: &'a str, body: &'a str) -> [(&'a str, &'a str); 6] {
    [
        ("MessageSid", message_sid),
        ("AccountSid", "AC00000000000000000000000000000001"),
        ("MessagingServiceSid", "MG00000000000000000000000000000001"),
        ("From", from),
        ("To", "+15555550100"),
        ("Body", body),
    ]
}

async fn send(fixture: &TestFixture, params: &[(&str, &str)]) -> String {
    let token = load_secret("twilio_auth_token")
        .unwrap()
        .parse::<Text>()
        .unwrap()
        .0;
    let sig = make_twilio_signature(TWILIO_URL, params, &token);

    let res = fixture
        .client
        .post("/api/webhooks/twilio")
        .header("host", TWILIO_HOST)
        .header("x-twilio-signature", &sig)
        .form(params)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["content-type"], "text/xml");
    res.text().await
}

/// The TwiML that texts each of `messages` back to whoever texted, in order.
fn reply(messages: &[&str]) -> String {
    let messages: String = messages
        .iter()
        .map(|message| format!("<Message>{message}</Message>"))
        .collect();
    format!(r#"<?xml version="1.0" encoding="UTF-8"?><Response>{messages}</Response>"#)
}

const NO_REPLY: &str = r#"<?xml version="1.0" encoding="UTF-8"?><Response></Response>"#;

const WELCOME: &str = "typesofants.org: welcome! suggest an ant with texts containing \"ant\", \
                       STOP to stop, or HELP to repeat this. contact: ants@typesofants.org";

/// The unreleased ants with this content, each by who suggested it.
async fn suggested_by(fixture: &TestFixture, content: &str) -> Vec<String> {
    fixture
        .state
        .dao
        .ants
        .get_unreleased(10_000, 0)
        .await
        .unwrap()
        .into_iter()
        .filter(|ant| ant.ant_name == content)
        .map(|ant| ant.created_by_username)
        .collect()
}

/// A number's first text, whatever it says, is welcomed.
#[tokio::test]
async fn twilio_webhook_returns_200_welcomes_first_text() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let twiml = text(&fixture, "SM1", "+15555550123", "hello there").await;

    assert_eq!(twiml, reply(&[WELCOME]));
}

/// A number's welcome, cleared, goes again on its next text, whatever it sent before.
#[tokio::test]
async fn twilio_webhook_returns_200_welcomes_again_once_cleared() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    text(&fixture, "SM1", "+15555550123", "hi").await;
    fixture
        .state
        .dao
        .pool
        .get()
        .await
        .unwrap()
        .execute(
            "update phone_number_campaign set welcome_message_received_at = null
             where phone_number = '+15555550123'",
            &[],
        )
        .await
        .unwrap();

    let twiml = text(&fixture, "SM2", "+15555550123", "hello again").await;

    assert_eq!(twiml, reply(&[WELCOME]));
}

/// Twilio answers STOP, HELP and the other keywords itself, HELP with this welcome.
#[tokio::test]
async fn twilio_webhook_returns_200_leaves_first_keyword_to_twilio() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let stop = text_keyword(&fixture, "SM1", "+15555550123", "STOP").await;
    let help = text_keyword(&fixture, "SM2", "+15555550124", "HELP").await;

    assert_eq!(stop, NO_REPLY);
    assert_eq!(help, NO_REPLY);
}

#[tokio::test]
async fn twilio_webhook_returns_200_ignores_text_without_ant() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    text(&fixture, "SM1", "+15555550123", "hi").await;

    let twiml = text(&fixture, "SM2", "+15555550123", "hello there").await;

    assert_eq!(twiml, NO_REPLY);
    assert_eq!(
        suggested_by(&fixture, "hello there").await,
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn twilio_webhook_returns_200_submits_ant_from_unknown_number() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    text(&fixture, "SM1", "+15555550123", "hi").await;

    let twiml = text(&fixture, "SM2", "+15555550123", "an ant who texts").await;

    assert_eq!(twiml, reply(&["typesofants.org: ant submitted"]));
    assert_eq!(
        suggested_by(&fixture, "an ant who texts").await,
        vec!["nobody".to_string()]
    );
}

/// A first text that's an ant is welcomed, then answered as an ant.
#[tokio::test]
async fn twilio_webhook_returns_200_welcomes_first_text_then_submits_ant() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let twiml = text(&fixture, "SM1", "+15555550123", "an ant who texts first").await;

    assert_eq!(twiml, reply(&[WELCOME, "typesofants.org: ant submitted"]));
    assert_eq!(
        suggested_by(&fixture, "an ant who texts first").await,
        vec!["nobody".to_string()]
    );
}

/// "ant" anywhere, in any case, even inside another word.
#[tokio::test]
async fn twilio_webhook_returns_200_submits_ant_in_any_case() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    text(&fixture, "SM1", "+15555550123", "hi").await;

    let twiml = text(&fixture, "SM2", "+15555550123", "GIANT Elephant").await;

    assert_eq!(twiml, reply(&["typesofants.org: ant submitted"]));
    assert_eq!(
        suggested_by(&fixture, "GIANT Elephant").await,
        vec!["nobody".to_string()]
    );
}

/// A text from a user's number is their suggestion, numbered among every ant they ever
/// suggested, from the site too, declined ones included.
#[tokio::test]
async fn twilio_webhook_returns_200_numbers_ant_from_users_number() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;
    let suggested: SuggestionResponse = fixture
        .client
        .post("/api/ants/suggest")
        .header("Cookie", &cookie)
        .json(&SuggestionRequest {
            suggestion_content: "an ant from the site".to_string(),
        })
        .send()
        .await
        .json()
        .await;
    let res = fixture
        .client
        .post("/api/ants/decline")
        .header("Cookie", &cookie)
        .json(&DeclineAntRequest {
            ant_id: suggested.ant.ant_id,
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    text(&fixture, "SM1", "+11112223333", "hi").await;

    let twiml = text(&fixture, "SM2", "+11112223333", "an ant from a phone").await;

    assert_eq!(
        twiml,
        reply(&["typesofants.org: ant #2 submitted, check it out at typesofants.org/feed"])
    );
    assert_eq!(
        suggested_by(&fixture, "an ant from a phone").await,
        vec!["user".to_string()]
    );
}

#[tokio::test]
async fn twilio_webhook_returns_200_refuses_ant_too_long() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let long = format!("ant{}", "s".repeat(98));
    text(&fixture, "SM1", "+15555550123", "hi").await;

    let twiml = text(&fixture, "SM2", "+15555550123", &long).await;

    assert_eq!(twiml, reply(&["typesofants.org: ant too long!"]));
    assert_eq!(suggested_by(&fixture, &long).await, Vec::<String>::new());
}

/// Twilio may deliver one text more than once: it's one ant, and each delivery gets its reply.
/// The welcome goes once.
#[tokio::test]
async fn twilio_webhook_returns_200_one_ant_per_message() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let first = text(&fixture, "SM1", "+11112223333", "an ant sent twice").await;
    let second = text(&fixture, "SM1", "+11112223333", "an ant sent twice").await;

    assert_eq!(
        first,
        reply(&[
            WELCOME,
            "typesofants.org: ant #1 submitted, check it out at typesofants.org/feed"
        ])
    );
    assert_eq!(
        second,
        reply(&["typesofants.org: ant #1 submitted, check it out at typesofants.org/feed"])
    );
    assert_eq!(
        suggested_by(&fixture, "an ant sent twice").await,
        vec!["user".to_string()]
    );
}

/// One text every two seconds from a number: one sooner is saved, not submitted, not answered.
/// The test clock moves one second each time the server reads it.
#[tokio::test]
async fn twilio_webhook_returns_200_ignores_texts_within_two_seconds() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let first = text(&fixture, "SM1", "+15555550123", "the first ant").await;
    let second = text(&fixture, "SM2", "+15555550123", "the second ant").await;
    let third = text(&fixture, "SM3", "+15555550123", "the third ant").await;

    assert_eq!(first, reply(&[WELCOME, "typesofants.org: ant submitted"]));
    assert_eq!(second, NO_REPLY);
    assert_eq!(third, reply(&["typesofants.org: ant submitted"]));
    assert_eq!(
        suggested_by(&fixture, "the second ant").await,
        Vec::<String>::new()
    );
    assert_eq!(saved_twilio_webhooks(&fixture).await.len(), 3);
}

#[tokio::test]
async fn twilio_webhook_returns_200_throttles_each_number_alone() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let first = text(&fixture, "SM1", "+15555550123", "an ant from one").await;
    let second = text(&fixture, "SM2", "+15555550124", "an ant from another").await;

    assert_eq!(first, reply(&[WELCOME, "typesofants.org: ant submitted"]));
    assert_eq!(second, reply(&[WELCOME, "typesofants.org: ant submitted"]));
}
