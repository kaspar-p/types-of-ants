use std::{
    env::set_var,
    sync::{Arc, Mutex},
};

use ant_on_the_web::email::{EmailError, EmailSender, MailjetEmailSender};
use axum::{extract::State, routing::post, Json, Router};
use base64::Engine;
use http::{HeaderMap, StatusCode};
use serde_json::{json, Value};
use tokio::net::TcpListener;

/// A message as Mailjet's Send API got it.
#[derive(Clone, Debug)]
struct MailjetMessage {
    authorization: String,
    body: Value,
}

type Received = Arc<Mutex<Vec<MailjetMessage>>>;

/// Mailjet refuses this recipient.
const REFUSED: &str = "refused@example.com";

async fn send(
    State(received): State<Received>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let to = body["Recipients"][0]["Email"].as_str().unwrap_or_default();
    let refused = to == REFUSED;
    received.lock().unwrap().push(MailjetMessage {
        authorization: headers
            .get("authorization")
            .map(|h| h.to_str().unwrap().to_string())
            .unwrap_or_default(),
        body: body.clone(),
    });

    if refused {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ErrorMessage": "Invalid recipient", "StatusCode": 400 })),
        );
    }

    (
        StatusCode::OK,
        Json(json!({
            "Sent": [{ "Email": to, "MessageID": 1, "MessageUUID": "mailjet-uuid" }]
        })),
    )
}

/// A stand-in for Mailjet's API, returning its URL and what it received.
async fn fake_mailjet() -> (String, Received) {
    let received: Received = Arc::new(Mutex::new(vec![]));
    let app = Router::new()
        .route("/v3/send", post(send))
        .with_state(received.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    (format!("http://{addr}"), received)
}

fn email(mailjet_url: &str) -> MailjetEmailSender {
    unsafe {
        set_var("TYPESOFANTS_SECRET_DIR", "./tests/integration/test-secrets");
        set_var("ANT_ON_THE_WEB_MAILJET_SENDER_EMAIL", "ants@typesofants.org");
        set_var("ANT_ON_THE_WEB_MAILJET_SENDER_FROM", "typesofants");
    };
    MailjetEmailSender::new(mailjet_url)
}

#[tokio::test]
async fn mailjet_send_returns_200_sends_subject_and_text_to_recipient() {
    let (url, received) = fake_mailjet().await;

    let id = match email(&url)
        .send_email(
            "someone@example.com",
            "your one-time code".to_string(),
            "your one-time code is: ant-abcde".to_string(),
        )
        .await
    {
        Ok(id) => id,
        Err(_) => panic!("sending failed"),
    };

    assert_eq!(id, "mailjet-uuid");

    let received = received.lock().unwrap();
    assert_eq!(received.len(), 1);
    let msg = &received[0];
    assert_eq!(
        msg.authorization,
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD
                .encode("test-mailjet-api-key:test-mailjet-secret-key")
        )
    );
    assert_eq!(
        msg.body,
        json!({
            "FromEmail": "ants@typesofants.org",
            "FromName": "typesofants",
            "Subject": "your one-time code",
            "Text-part": "your one-time code is: ant-abcde",
            "Recipients": [{ "Email": "someone@example.com" }],
        })
    );
}

#[tokio::test]
async fn mailjet_send_returns_400_is_an_error() {
    let (url, _) = fake_mailjet().await;

    let res = email(&url)
        .send_email(REFUSED, "subject".to_string(), "content".to_string())
        .await;

    assert!(matches!(res, Err(EmailError::InternalServerError(_))));
}

/// Mailjet unreachable is an error, not a panic.
#[tokio::test]
async fn mailjet_send_returns_error_unreachable() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);

    let res = email(&url)
        .send_email("someone@example.com", "subject".to_string(), "content".to_string())
        .await;

    assert!(matches!(res, Err(EmailError::InternalServerError(_))));
}
