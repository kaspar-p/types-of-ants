use ant_zookeeper::routes::deployment::RetryRequest;
use http::StatusCode;
use stdext::function_name;
use tokio::test;
use tracing_test::traced_test;

use crate::fixture::Fixture;

#[test]
#[traced_test]
async fn deployment_retry_returns_400_unknown_node() {
    let fixture = Fixture::new(function_name!()).await;

    let req = RetryRequest {
        node_id: "node-unknown".to_string(),
    };
    let res = fixture
        .client
        .post("/deployment/retry")
        .json(&req)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[test]
#[traced_test]
async fn deployment_deployments_returns_200_cors_allows_zookeeper_fe_origin() {
    let fixture = Fixture::new(function_name!()).await;

    let response = fixture
        .client
        .get("/deployment/deployments")
        .header("Origin", "http://localhost:3000")
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .map(|v| v.to_str().unwrap()),
        Some("http://localhost:3000")
    );
}

#[test]
#[traced_test]
async fn deployment_deployments_returns_200_without_cors_headers_unknown_origin() {
    let fixture = Fixture::new(function_name!()).await;

    // Only ant-zookeeper-fe may read responses from a browser, not any page on any origin.
    let response = fixture
        .client
        .get("/deployment/deployments")
        .header("Origin", "https://example.com")
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(response
        .headers()
        .get("access-control-allow-origin")
        .is_none());
}
