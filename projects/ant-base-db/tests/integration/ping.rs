use http::StatusCode;
use tracing_test::traced_test;

use crate::fixture::{PgDump, TestFixture};

/// Docker's health check asks it, with no token: the hand has no Postgres of its own to ask.
#[tokio::test]
#[traced_test]
async fn ping_returns_200_without_a_token() {
    let fixture = TestFixture::new(PgDump::Real).await;

    let res = fixture.client.get("/ping").send().await;

    assert_eq!(res.status(), StatusCode::OK);
}

/// `ant-db-hand health`, the container's health check, passes while the hand serves.
#[tokio::test]
#[traced_test]
async fn health_passes_while_the_hand_serves() {
    let fixture = TestFixture::new(PgDump::Real).await;

    ant_base_db::health::check(&fixture.client.base_url())
        .await
        .unwrap();
}

/// It fails when nothing answers on the hand's port.
#[tokio::test]
#[traced_test]
async fn health_fails_with_nothing_serving() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);

    let result = ant_base_db::health::check(&format!("http://{address}")).await;

    assert!(result.is_err());
}
