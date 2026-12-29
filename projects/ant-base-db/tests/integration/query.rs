use http::StatusCode;
use serde_json::{json, Value};
use tracing_test::traced_test;

use crate::fixture::{TestFixture, BACKUP, PERSON};

/// ant-backing-it-up takes dumps; reading through /query is a person's, with `ah tool db query`.
#[tokio::test]
#[traced_test]
async fn query_returns_403_caller_not_a_person() {
    let fixture = TestFixture::with_query().await;

    let res = fixture.post(BACKUP, "/query")
        .json(&json!({ "sql": "select 1" }))
        .send()
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

/// A hand without a query role, like every database's but ant-data-silo's, has no /query.
#[tokio::test]
#[traced_test]
async fn query_returns_404_hand_without_query_role() {
    let fixture = TestFixture::new(crate::fixture::PgDump::Real).await;

    let res = fixture.post(PERSON, "/query")
        .json(&json!({ "sql": "select 1" }))
        .send()
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

/// The answer's columns, and each row's values as Postgres writes them, null as null.
#[tokio::test]
#[traced_test]
async fn query_returns_200_columns_and_rows() {
    let fixture = TestFixture::with_query().await;

    let res = fixture.post(PERSON, "/query")
        .json(&json!({ "sql": "select ant_id, suggestion from ant order by ant_id" }))
        .send()
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.json::<Value>().await.unwrap(),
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

    let res = fixture.post(PERSON, "/query")
        .json(&json!({ "sql": "select nothing from nowhere" }))
        .send()
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(res.json::<Value>().await.unwrap()["error"]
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
        let res = fixture.post(PERSON, "/query")
            .json(&json!({ "sql": sql }))
            .send()
        .await
        .unwrap();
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

    let res = fixture.post(PERSON, "/query")
        .json(&json!({ "sql": "select generate_series(1, 1000000)" }))
        .send()
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(res.json::<Value>().await.unwrap()["error"]
        .as_str()
        .unwrap()
        .contains("rows"));
}
