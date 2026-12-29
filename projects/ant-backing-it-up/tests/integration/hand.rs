use ant_backing_it_up::hand::{dump_from, HandError};
use ant_library_test::axum_test_client::TestClient;
use ant_library::http::reqwest;
use axum::{body::Body, response::Response, routing::get, Router};
use futures::{stream, StreamExt};
use http::StatusCode;
use tracing_test::traced_test;

const DUMP: &str = "CREATE TABLE ant (ant_id int);\nCOPY ant FROM stdin;\n1\n\\.\n";

/// A hand that serves DUMP, as ant-db-hand does.
fn whole_hand() -> Router {
    Router::new().route("/dump", get(|| async { Response::new(Body::from(DUMP)) }))
}

/// A hand that refuses its caller, as ant-db-hand does one it doesn't admit.
fn refusing_hand() -> Router {
    Router::new().route("/dump", get(|| async { StatusCode::FORBIDDEN }))
}

fn get_dump(hand: &TestClient) -> reqwest::RequestBuilder {
    reqwest::Client::new().get(format!("{}/dump", hand.base_url()))
}

/// A hand whose pg_dump fails after the first bytes have gone out: the body breaks.
fn breaking_hand() -> Router {
    Router::new().route(
        "/dump",
        get(|| async {
            let first = stream::once(async {
                Ok::<_, std::io::Error>(bytes::Bytes::from_static(
                    b"CREATE TABLE ant (ant_id int);\n",
                ))
            });
            let failure = stream::once(async {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                Err(std::io::Error::other("pg_dump failed partway"))
            });
            Response::new(Body::from_stream(first.chain(failure)))
        }),
    )
}

#[tokio::test]
#[traced_test]
async fn dump_from_writes_the_whole_dump() {
    let hand = TestClient::new(whole_hand()).await;
    let dir = tempfile::TempDir::new().unwrap();
    let file = dir.path().join("dump.sql");

    let size = dump_from(get_dump(&hand), &file)
    .await
    .unwrap();

    assert_eq!(std::fs::read_to_string(&file).unwrap(), DUMP);
    assert_eq!(size, DUMP.len() as u64);
}

#[tokio::test]
#[traced_test]
async fn dump_from_fails_on_an_error_status() {
    let hand = TestClient::new(refusing_hand()).await;
    let dir = tempfile::TempDir::new().unwrap();
    let file = dir.path().join("dump.sql");

    let res = dump_from(get_dump(&hand), &file)
    .await;

    assert!(
        matches!(res, Err(HandError::Status(reqwest::StatusCode::FORBIDDEN))),
        "{res:?}"
    );
    assert!(!file.exists());
}

/// Part of a dump is never kept as if it were all of it.
#[tokio::test]
#[traced_test]
async fn dump_from_fails_on_a_broken_transfer_and_keeps_no_file() {
    let hand = TestClient::new(breaking_hand()).await;
    let dir = tempfile::TempDir::new().unwrap();
    let file = dir.path().join("dump.sql");

    let res = dump_from(get_dump(&hand), &file)
    .await;

    assert!(matches!(res, Err(HandError::Transfer(_))), "{res:?}");
    assert!(!file.exists());
}
