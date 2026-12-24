use http::StatusCode;
use serde_json::{json, Value};
use tracing_test::traced_test;

use crate::fixture::{TestFixture, AH_TOKEN, BACKUP_TOKEN};

#[tokio::test]
#[traced_test]
async fn query_returns_401_missing_token() {
    let fixture = TestFixture::with_query().await;

    let res = fixture
        .client
        .post("/query")
        .json(&json!({ "sql": "select 1" }))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

/// ant-backing-it-up takes dumps; reading through /query is ah's.
#[tokio::test]
#[traced_test]
async fn query_returns_403_client_not_allowed() {
    let fixture = TestFixture::with_query().await;

    let res = fixture
        .client
        .post("/query")
        .header("Authorization", &format!("Bearer {BACKUP_TOKEN}"))
        .json(&json!({ "sql": "select 1" }))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

/// A hand without a query role, like every database's but ant-data-silo's, has no /query.
#[tokio::test]
#[traced_test]
async fn query_returns_404_hand_without_query_role() {
    let fixture = TestFixture::new(crate::fixture::PgDump::Real).await;

    let res = fixture
        .client
        .post("/query")
        .header("Authorization", &format!("Bearer {AH_TOKEN}"))
        .json(&json!({ "sql": "select 1" }))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

/// The answer's columns, and each row's values as Postgres writes them, null as null.
#[tokio::test]
#[traced_test]
async fn query_returns_200_columns_and_rows() {
    let fixture = TestFixture::with_query().await;

    let res = fixture
        .client
        .post("/query")
        .header("Authorization", &format!("Bearer {AH_TOKEN}"))
        .json(&json!({ "sql": "select ant_id, suggestion from ant order by ant_id" }))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.json::<Value>().await,
        json!({
            "columns": ["ant_id", "suggestion"],
            "rows": [["1", "ants that query"], ["2", null]],
        })
    );
}

/// Postgres's own words for what's wrong with the query.
#[tokio::test]
#[traced_test]
async fn query_returns_400_invalid_sql() {
    let fixture = TestFixture::with_query().await;

    let res = fixture
        .client
        .post("/query")
        .header("Authorization", &format!("Bearer {AH_TOKEN}"))
        .json(&json!({ "sql": "select nothing from nowhere" }))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(res.json::<Value>().await["error"]
        .as_str()
        .unwrap()
        .contains("nowhere"));
}

/// The query role reads; a write is refused, even after turning off read-only.
#[tokio::test]
#[traced_test]
async fn query_returns_400_write() {
    let fixture = TestFixture::with_query().await;

    for sql in [
        "delete from ant",
        "set default_transaction_read_only = off; delete from ant",
        "create table mine (x int)",
    ] {
        let res = fixture
            .client
            .post("/query")
            .header("Authorization", &format!("Bearer {AH_TOKEN}"))
            .json(&json!({ "sql": sql }))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{sql}");
    }
    let count: i64 = fixture
        .connect("typesofants")
        .await
        .query_one("select count(*) from ant", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(count, 2);
}

/// An answer too big to hold is refused, not held in the hand's memory until it runs out.
#[tokio::test]
#[traced_test]
async fn query_returns_400_too_many_rows() {
    let fixture = TestFixture::with_query().await;

    let res = fixture
        .client
        .post("/query")
        .header("Authorization", &format!("Bearer {AH_TOKEN}"))
        .json(&json!({ "sql": "select generate_series(1, 1000000)" }))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(res.json::<Value>().await["error"]
        .as_str()
        .unwrap()
        .contains("rows"));
}
