use std::sync::atomic::Ordering;

use ant_gateway_config::route::Route;
use hyper::StatusCode;
use serde_json::json;
use tracing_test::traced_test;

use crate::fixture::{route, TestFixture};

async fn put(fixture: &TestFixture, route: &Route) -> StatusCode {
    fixture
        .client
        .put("/routes/route")
        .json(route)
        .send()
        .await
        .status()
}

async fn list(fixture: &TestFixture) -> Vec<Route> {
    fixture
        .client
        .get("/routes/routes")
        .send()
        .await
        .json()
        .await
}

#[tokio::test]
#[traced_test]
async fn route_returns_200_written_and_reloaded() {
    let fixture = TestFixture::new().await;
    let web = route("ant-on-the-web", "web.typesofants.org", &["/api"], 3231);

    assert_eq!(put(&fixture, &web).await, StatusCode::OK);

    assert!(fixture.conf().contains("server_name web.typesofants.org;"));
    assert!(fixture
        .conf()
        .contains("server antworker001.hosts.typesofants.org:3231"));
    assert_eq!(fixture.reloads(), 1);
    assert_eq!(list(&fixture).await, vec![web]);
}

/// A deploy sends the project's route again, with its current upstreams.
#[tokio::test]
#[traced_test]
async fn route_returns_200_replaced_on_update() {
    let fixture = TestFixture::new().await;
    put(
        &fixture,
        &route("ant-on-the-web", "web.typesofants.org", &["/api"], 3231),
    )
    .await;
    let moved = route("ant-on-the-web", "web.typesofants.org", &["/api"], 4000);

    assert_eq!(put(&fixture, &moved).await, StatusCode::OK);

    assert!(fixture.conf().contains(":4000"));
    assert!(!fixture.conf().contains(":3231"));
    assert_eq!(list(&fixture).await, vec![moved]);
}

#[tokio::test]
#[traced_test]
async fn route_returns_409_path_claimed_by_another_project() {
    let fixture = TestFixture::new().await;
    put(
        &fixture,
        &route("ant-on-the-web", "web.typesofants.org", &["/api"], 3231),
    )
    .await;
    let conf = fixture.conf();

    let status = put(
        &fixture,
        &route("ant-other", "web.typesofants.org", &["/api"], 4000),
    )
    .await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(fixture.conf(), conf);
}

#[tokio::test]
#[traced_test]
async fn route_returns_400_nginx_syntax_in_a_path() {
    let fixture = TestFixture::new().await;

    let status = put(
        &fixture,
        &route(
            "ant-on-the-web",
            "typesofants.org",
            &["/api; return 200"],
            3231,
        ),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(list(&fixture).await.is_empty());
}

/// A config nginx rejects never replaces the last good one, and isn't stored.
#[tokio::test]
#[traced_test]
async fn route_returns_503_rejected_by_nginx_keeps_the_last_good_config() {
    let fixture = TestFixture::new().await;
    let web = route("ant-on-the-web", "web.typesofants.org", &["/api"], 3231);
    put(&fixture, &web).await;
    let conf = fixture.conf();
    fixture.nginx.rejects.store(true, Ordering::SeqCst);

    let status = put(
        &fixture,
        &route("ant-monitor", "ant-monitor.typesofants.org", &[], 3242),
    )
    .await;

    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(fixture.conf(), conf);
    assert_eq!(fixture.reloads(), 1);
    assert_eq!(list(&fixture).await, vec![web]);
}

#[tokio::test]
#[traced_test]
async fn route_returns_200_deleted() {
    let fixture = TestFixture::new().await;
    put(
        &fixture,
        &route("ant-monitor", "ant-monitor.typesofants.org", &[], 3242),
    )
    .await;

    let status = fixture
        .client
        .delete("/routes/route")
        .json(&json!({ "project": "ant-monitor", "env": "prod", "domain": "ant-monitor.typesofants.org" }))
        .send()
        .await
        .status();

    assert_eq!(status, StatusCode::OK);
    assert!(!fixture.conf().contains("ant-monitor.typesofants.org"));
    assert!(list(&fixture).await.is_empty());
}

#[tokio::test]
#[traced_test]
async fn route_returns_200_deleted_when_missing() {
    let fixture = TestFixture::new().await;

    let status = fixture
        .client
        .delete("/routes/route")
        .json(&json!({ "project": "ant-monitor", "env": "prod", "domain": "ant-monitor.typesofants.org" }))
        .send()
        .await
        .status();

    assert_eq!(status, StatusCode::OK);
}

/// The stored routes outlive the process: a restart renders them again.
#[tokio::test]
#[traced_test]
async fn routes_are_rendered_again_on_startup() {
    let fixture = TestFixture::new().await;
    put(
        &fixture,
        &route("ant-monitor", "ant-monitor.typesofants.org", &[], 3242),
    )
    .await;
    std::fs::remove_file(&fixture.conf_path).unwrap();

    let restarted = ant_gateway_config::state::AntGatewayConfigState::new(
        fixture.store_path.clone(),
        fixture.conf_path.clone(),
        ant_gateway_config::render::RenderConfig {
            certificate: "/run/secrets/tls_cert".to_string(),
            certificate_key: "/run/secrets/tls_key".to_string(),
            lan_cidrs: vec![],
            cache_dir: "/var/cache/nginx/ant-routes".to_string(),
            identity_dir: "/run/typesofants/tls".to_string(),
        },
        fixture.nginx.clone(),
    )
    .unwrap();
    restarted.apply_stored().await.unwrap();

    assert!(fixture
        .conf()
        .contains("server_name ant-monitor.typesofants.org;"));
}

/// ant-gateway may not have started yet, so nothing has made routes.d.
#[tokio::test]
#[traced_test]
async fn route_returns_200_creates_the_config_directory() {
    let dir = tempfile::TempDir::new().unwrap();
    let conf_path = dir
        .path()
        .join("ant-gateway")
        .join("routes.d")
        .join("routes.conf");
    let state = ant_gateway_config::state::AntGatewayConfigState::new(
        dir.path().join("routes.json"),
        conf_path.clone(),
        ant_gateway_config::render::RenderConfig {
            certificate: "/run/secrets/tls_cert".to_string(),
            certificate_key: "/run/secrets/tls_key".to_string(),
            lan_cidrs: vec![],
            cache_dir: "/var/cache/nginx/ant-routes".to_string(),
            identity_dir: "/run/typesofants/tls".to_string(),
        },
        std::sync::Arc::new(crate::fixture::FakeNginx::default()),
    )
    .unwrap();
    let client =
        ant_library_test::axum_test_client::TestClient::new(ant_gateway_config::make_routes(state))
            .await;

    let status = client
        .put("/routes/route")
        .json(&route(
            "ant-monitor",
            "ant-monitor.typesofants.org",
            &[],
            3242,
        ))
        .send()
        .await
        .status();

    assert_eq!(status, StatusCode::OK);
    assert!(conf_path.exists());
}

/// The main site is a route like any other. While ant-gateway's nginx.conf still serves it, its own
/// server comes first and wins, the route's waits behind it.
#[tokio::test]
#[traced_test]
async fn route_returns_200_main_site() {
    let fixture = TestFixture::new().await;

    for domain in ["typesofants.org", "beta.typesofants.org"] {
        let status = put(&fixture, &route("ant-on-the-web", domain, &["/api"], 3231)).await;

        assert_eq!(status, StatusCode::OK, "{domain}");
        assert!(fixture.conf().contains(&format!("server_name {domain};")));
    }
}
