use ant_backing_it_up::hand::{dump_from, HandError};
use ant_library_test::axum_test_client::TestClient;
use axum::{body::Body, http::HeaderMap, response::Response, routing::get, Router};
use futures::{stream, StreamExt};
use http::StatusCode;
use tracing_test::traced_test;

const TOKEN: &str = "backing-it-up-token";
const DUMP: &str = "CREATE TABLE ant (ant_id int);\nCOPY ant FROM stdin;\n1\n\\.\n";

/// A hand that serves DUMP to TOKEN, as ant-db-hand does.
fn whole_hand() -> Router {
    Router::new().route(
        "/dump",
        get(|headers: HeaderMap| async move {
            match headers.get("authorization").and_then(|v| v.to_str().ok()) {
                Some(v) if v == format!("Bearer {TOKEN}") => Response::new(Body::from(DUMP)),
                _ => Response::builder()
                    .status(StatusCode::UNAUTHORIZED)
                    .body(Body::empty())
                    .unwrap(),
            }
        }),
    )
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

    let size = dump_from(
        &reqwest::Client::new(),
        &format!("{}/dump", hand.base_url()),
        TOKEN,
        &file,
    )
    .await
    .unwrap();

    assert_eq!(std::fs::read_to_string(&file).unwrap(), DUMP);
    assert_eq!(size, DUMP.len() as u64);
}

#[tokio::test]
#[traced_test]
async fn dump_from_fails_on_an_error_status() {
    let hand = TestClient::new(whole_hand()).await;
    let dir = tempfile::TempDir::new().unwrap();
    let file = dir.path().join("dump.sql");

    let res = dump_from(
        &reqwest::Client::new(),
        &format!("{}/dump", hand.base_url()),
        "not-the-token",
        &file,
    )
    .await;

    assert!(
        matches!(res, Err(HandError::Status(StatusCode::UNAUTHORIZED))),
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

    let res = dump_from(
        &reqwest::Client::new(),
        &format!("{}/dump", hand.base_url()),
        TOKEN,
        &file,
    )
    .await;

    assert!(matches!(res, Err(HandError::Transfer(_))), "{res:?}");
    assert!(!file.exists());
}
