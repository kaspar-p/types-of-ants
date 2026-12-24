use std::{
    collections::HashMap,
    env::set_var,
    sync::{Arc, Mutex},
};

use ant_on_the_web::sms::{Sms, SmsError, SmsSender};
use axum::{
    extract::{Path, State},
    routing::post,
    Form, Json, Router,
};
use base64::Engine;
use http::{HeaderMap, StatusCode};
use serde_json::{json, Value};
use tokio::net::TcpListener;

/// A message as Twilio's Messages API got it.
#[derive(Clone, Debug)]
struct TwilioMessage {
    account: String,
    authorization: String,
    form: HashMap<String, String>,
}

type Received = Arc<Mutex<Vec<TwilioMessage>>>;

/// Twilio refuses this number, like one that can't receive texts.
const UNREACHABLE: &str = "+15005550001";

async fn messages(
    State(received): State<Received>,
    Path(account): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    let to = form.get("To").cloned().unwrap_or_default();
    received.lock().unwrap().push(TwilioMessage {
        account,
        authorization: headers
            .get("authorization")
            .map(|h| h.to_str().unwrap().to_string())
            .unwrap_or_default(),
        form,
    });

    if to == UNREACHABLE {
        return (
            StatusCode::BAD_REQUEST,
            Json(
                json!({ "code": 21211, "message": "The 'To' number is not a valid phone number." }),
            ),
        );
    }

    (StatusCode::CREATED, Json(json!({ "sid": "SM-test" })))
}

/// A stand-in for Twilio's API, returning its URL and what it received.
async fn fake_twilio() -> (String, Received) {
    let received: Received = Arc::new(Mutex::new(vec![]));
    let app = Router::new()
        .route(
            "/2010-04-01/Accounts/{account}/Messages.json",
            post(messages),
        )
        .with_state(received.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    (format!("http://{addr}"), received)
}

fn sms(twilio_url: &str) -> Sms {
    unsafe { set_var("TYPESOFANTS_SECRET_DIR", "./tests/integration/test-secrets") };
    Sms::new(twilio_url)
}

#[tokio::test]
async fn twilio_messages_returns_201_sends_to_and_body() {
    let (url, received) = fake_twilio().await;

    let sid = match sms(&url)
        .send_msg(
            "+11112223333",
            "[typesofants.org] your one-time code is: ant-abcde",
        )
        .await
    {
        Ok(sid) => sid,
        Err(_) => panic!("sending failed"),
    };

    assert_eq!(sid, "SM-test");

    let received = received.lock().unwrap();
    assert_eq!(received.len(), 1);
    let msg = &received[0];
    assert_eq!(msg.account, "AC00000000000000000000000000000000");
    // The restricted API key, not the account's auth token, which can do anything to the account.
    assert_eq!(
        msg.authorization,
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD
                .encode("SK00000000000000000000000000000000:test-twilio-api-key-secret")
        )
    );
    assert_eq!(msg.form.get("To").unwrap(), "+11112223333");
    assert_eq!(msg.form.get("From").unwrap(), "+15550000000");
    assert_eq!(
        msg.form.get("Body").unwrap(),
        "[typesofants.org] your one-time code is: ant-abcde"
    );
}

#[tokio::test]
async fn twilio_messages_returns_400_bad_phone_number() {
    let (url, _) = fake_twilio().await;

    let res = sms(&url).send_msg(UNREACHABLE, "hello").await;

    assert!(matches!(res, Err(SmsError::BadPhoneNumber)));
}
