use tracing_test::traced_test;

use crate::fixture::{PgDump, TestFixture};

/// `ant-db-hand health`, the container's health check, passes while the hand serves, asking it as
/// the database's identity, the hand's own: the hand has no Postgres of its own to ask.
#[tokio::test]
#[traced_test]
async fn health_passes_while_the_hand_serves() {
    let fixture = TestFixture::new(PgDump::Real).await;

    ant_base_db::health::check(fixture.port(), fixture.identity())
        .await
        .unwrap();
}

/// And while a hand without an identity, as in `ah dev`, serves plain HTTP.
#[tokio::test]
#[traced_test]
async fn health_passes_while_a_hand_without_an_identity_serves() {
    let fixture = TestFixture::without_identity().await;

    ant_base_db::health::check(fixture.port(), None)
        .await
        .unwrap();
}

/// It fails when nothing answers on the hand's port.
#[tokio::test]
#[traced_test]
async fn health_fails_with_nothing_serving() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let result = ant_base_db::health::check(port, None).await;

    assert!(result.is_err());
}
