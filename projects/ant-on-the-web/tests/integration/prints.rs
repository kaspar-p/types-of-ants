use crate::fixture::{FixtureOptions, TestFixture};
use http::StatusCode;

/// A user prints one message a day: the second is refused before it reaches the printer.
#[tokio::test]
async fn prints_msg_returns_429_second_message_in_a_day() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let first = fixture
        .client
        .post("/api/prints/msg")
        .header("Cookie", cookie.as_str())
        .body("hello".to_string())
        .send()
        .await;
    assert_ne!(first.status(), StatusCode::TOO_MANY_REQUESTS);

    let second = fixture
        .client
        .post("/api/prints/msg")
        .header("Cookie", cookie.as_str())
        .body("hello again".to_string())
        .send()
        .await;
    assert_eq!(second.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(second.text().await, "Throttling limit reached.");
}

/// Printing needs a login, and a request without one is told so, not a server error.
#[tokio::test]
async fn prints_msg_returns_401_logged_out() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = fixture
        .client
        .post("/api/prints/msg")
        .body("hello".to_string())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}
