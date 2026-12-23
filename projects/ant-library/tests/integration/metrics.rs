use std::sync::Arc;

use ant_library::{db::database_connection, metrics::Telemetry};
use ant_library_test::db::TestDatabase;
use axum::body::Body;
use http::{Request, StatusCode};
use tower::ServiceExt;
use tracing_test::traced_test;

async fn scrape(telemetry: &Telemetry) -> String {
    let res = telemetry
        .metrics_router()
        .oneshot(Request::get("/metrics").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    String::from_utf8(body.to_vec()).unwrap()
}

/// The value of one series, by its exact name and labels.
fn sample(text: &str, series: &str) -> Option<f64> {
    text.lines()
        .find(|line| line.starts_with(&format!("{series} ")))
        .map(|line| line.rsplit(' ').next().unwrap().parse().unwrap())
}

/// A histogram's bucket bounds in order, from its `_bucket` series with these labels before `le`.
fn bucket_bounds(text: &str, series: &str) -> Vec<f64> {
    text.lines()
        .filter(|line| line.starts_with(&format!("{series}_bucket{{")))
        .filter_map(|line| line.split("le=\"").nth(1)?.split('"').next())
        .filter(|le| *le != "+Inf")
        .map(|le| le.parse().unwrap())
        .collect()
}

/// A quantile interpolates within one bucket: with bounds at most sqrt(2) apart, a 680ms request
/// reads as at most 905ms. Doubling buckets read it as 0.88s.
fn assert_quantiles_within_sqrt2(text: &str, series: &str) {
    let bounds = bucket_bounds(text, series);
    assert!(bounds.len() > 1, "no buckets for {series} in:\n{text}");
    for pair in bounds.windows(2) {
        assert!(
            pair[1] / pair[0] <= std::f64::consts::SQRT_2 + 1e-9,
            "{series} buckets {} and {} in:\n{text}",
            pair[0],
            pair[1]
        );
    }
}

#[tokio::test]
async fn metrics_returns_200_request_duration_buckets_at_most_sqrt2_apart() {
    let telemetry = Telemetry::new("ant-on-the-web");
    let router = telemetry
        .instrument(axum::Router::new().route("/ok", axum::routing::get(|| async { "ok" })));
    let res = router
        .oneshot(Request::get("/ok").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();

    let text = scrape(&telemetry).await;
    let bounds = bucket_bounds(&text, "ant_on_the_web_http_request_duration_seconds");
    assert!(bounds.first().is_some_and(|b| *b <= 0.005), "{text}");
    assert!(bounds.last().is_some_and(|b| *b >= 10.0), "{text}");
    assert_quantiles_within_sqrt2(&text, "ant_on_the_web_http_request_duration_seconds");
}

/// Every checkout is a query in the DAOs' style, so checkouts per request is queries per request.
#[tokio::test]
#[traced_test]
async fn metrics_returns_200_db_pool_checkouts_and_connections() {
    let db = TestDatabase::new("ant-data-farm").await;
    let pool = Arc::new(database_connection(&db.config).await.unwrap());

    let mut telemetry = Telemetry::new("ant-on-the-web");
    telemetry.register_pool(pool.clone());
    let before = scrape(&telemetry).await;
    let started = sample(
        &before,
        "ant_on_the_web_db_pool_checkouts_total{wait=\"immediate\"}",
    )
    .unwrap_or(0.0)
        + sample(
            &before,
            "ant_on_the_web_db_pool_checkouts_total{wait=\"waited\"}",
        )
        .unwrap_or(0.0);

    for _ in 0..3 {
        let con = pool.get().await.unwrap();
        con.query_one("select 1", &[]).await.unwrap();
    }
    let held = pool.get().await.unwrap();

    let text = scrape(&telemetry).await;
    let checkouts = sample(
        &text,
        "ant_on_the_web_db_pool_checkouts_total{wait=\"immediate\"}",
    )
    .unwrap()
        + sample(
            &text,
            "ant_on_the_web_db_pool_checkouts_total{wait=\"waited\"}",
        )
        .unwrap();
    assert_eq!(checkouts - started, 4.0, "{text}");
    assert_eq!(
        sample(
            &text,
            "ant_on_the_web_db_pool_checkouts_total{wait=\"timed_out\"}"
        ),
        Some(0.0),
        "{text}"
    );
    assert!(
        sample(&text, "ant_on_the_web_db_pool_checkout_wait_seconds_total").is_some(),
        "{text}"
    );
    assert_eq!(
        sample(
            &text,
            "ant_on_the_web_db_pool_connections{state=\"in_use\"}"
        ),
        Some(1.0),
        "{text}"
    );
    assert!(
        sample(&text, "ant_on_the_web_db_pool_connections{state=\"idle\"}").is_some(),
        "{text}"
    );
    assert!(
        sample(&text, "ant_on_the_web_db_pool_connections_opened_total").unwrap() >= 1.0,
        "{text}"
    );
    drop(held);
}

/// How long each checkout holds its connection, a query's time as the service sees it: the
/// network, the database and both hosts' CPUs, which the database's own timing leaves out.
#[tokio::test]
#[traced_test]
async fn metrics_returns_200_db_pool_connection_held_seconds() {
    let db = TestDatabase::new("ant-data-farm").await;
    let pool = Arc::new(database_connection(&db.config).await.unwrap());

    let mut telemetry = Telemetry::new("ant-on-the-web");
    telemetry.register_pool(pool.clone());
    let before = scrape(&telemetry).await;
    let count = |text: &str| sample(text, "ant_on_the_web_db_pool_held_seconds_count");
    let sum = |text: &str| sample(text, "ant_on_the_web_db_pool_held_seconds_sum");

    for _ in 0..3 {
        let con = pool.get().await.unwrap();
        con.query_one("select pg_sleep(0.05)", &[]).await.unwrap();
    }

    let text = scrape(&telemetry).await;
    assert_eq!(
        count(&text).unwrap() - count(&before).unwrap_or(0.0),
        3.0,
        "{text}"
    );
    assert!(
        sum(&text).unwrap() - sum(&before).unwrap_or(0.0) >= 0.15,
        "{text}"
    );
    assert_quantiles_within_sqrt2(&text, "ant_on_the_web_db_pool_held_seconds");
}
