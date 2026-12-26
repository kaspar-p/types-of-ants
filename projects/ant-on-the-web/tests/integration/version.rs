use crate::fixture::{FixtureOptions, TestFixture, VERSION};
use http::StatusCode;
use tracing_test::traced_test;

/// The version is read once, at startup, so a request only writes its page visit, after the
/// response.
#[tokio::test]
#[traced_test]
async fn version_returns_200_taking_one_database_connection() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    // The first visit reads the "nobody" user, every later one knows it.
    fixture.client.get("/api/version").send().await;
    fixture.settled().await;

    let before = fixture.checkouts();
    let res = fixture.client.get("/api/version").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    fixture.settled().await;

    assert_eq!(fixture.checkouts() - before, 1);
    assert_eq!(res.text().await, VERSION);
}

/// A browser can hold an auth cookie that no longer verifies, like one signed with a key since
/// replaced. A public page treats it as no login, and counts it.
#[tokio::test]
#[traced_test]
async fn version_returns_200_auth_cookie_not_verified() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let res = fixture
        .client
        .get("/api/version")
        .header("Cookie", "typesofants_auth=blahblahblah")
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.text().await, VERSION);
    assert_eq!(fixture.invalid_auth_tokens().await, 1);
}
