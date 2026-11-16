use hyper::StatusCode;
use stdext::function_name;
use tracing_test::traced_test;

use crate::fixture::TestFixture;

#[traced_test]
#[tokio::test]
async fn ping_healthy() {
    let fixture = TestFixture::new(function_name!()).await;

    let response = fixture.client.get("/ping").send().await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.text().await, "healthy ant");
}

#[traced_test]
#[tokio::test]
async fn ping_returns_200_without_cors_headers() {
    let fixture = TestFixture::new(function_name!()).await;

    // ant-host-agent has no browser callers, so a page on any origin must not be allowed to read
    // its responses.
    let response = fixture
        .client
        .get("/ping")
        .header("Origin", "https://example.com")
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(response
        .headers()
        .get("access-control-allow-origin")
        .is_none());
}
