//! ant-bouncer in front of a program serving plain HTTP on 127.0.0.1, with certificates from a test
//! CA shaped like ant-notary's.

use std::net::SocketAddr;

use ant_library::{
    http::reqwest,
    sd::Role,
    tls::{self, Files},
};
use ant_library_test::tls_fixture::Ca;
use anthill_manifest::AnthillManifest;
use axum::{Router, extract::Request, routing::any};
use http::StatusCode;
use tempfile::TempDir;

const EXPORTER: &str = "service.ant-worker-ebpf-exporter.infra";
const SITE: &str = "service.ant-monitor-fe.prod";
const CA: &str = "service.ant-notary.infra";

/// A program behind the bouncer, answering with the method, path and query it got, and the body.
async fn program() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let router = Router::new().fallback(any(|req: Request| async move {
        let line = format!("{} {}", req.method(), req.uri());
        let body = axum::body::to_bytes(req.into_body(), usize::MAX)
            .await
            .unwrap();
        format!("{line} {}", String::from_utf8_lossy(&body))
    }));
    tokio::spawn(async move { axum::serve(listener, router).await });
    port
}

/// An exporter's anthill.json, ant-bouncer in front of its metrics port `to`.
fn exporter(to: u16) -> AnthillManifest {
    serde_json::from_value(serde_json::json!({
        "project": "ant-worker-ebpf-exporter",
        "build": "makefile",
        "cluster": "global_infrastructure",
        "ports": { "metrics": to, "bouncer": { "port": 1, "bounces": "metrics" } },
        "tls": { "callers": [] }
    }))
    .unwrap()
}

/// A site's anthill.json, ant-bouncer in front of its primary port `to`, which serves its metrics
/// too when `metrics`.
fn site(to: u16, metrics: bool) -> AnthillManifest {
    let mut ports =
        serde_json::json!({ "primary": to, "bouncer": { "port": 1, "bounces": "primary" } });
    if metrics {
        ports["metrics"] = to.into();
    }
    serde_json::from_value(serde_json::json!({
        "project": "ant-monitor-fe",
        "build": "docker",
        "ports": ports,
        "tls": { "callers": ["service.ant-gateway"] }
    }))
    .unwrap()
}

/// A CA's anthill.json, ant-bouncer in front of its metrics port `to`, beside its primary port
/// `primary`, which serves TLS of its own.
fn ca_server(primary: u16, to: u16) -> AnthillManifest {
    serde_json::from_value(serde_json::json!({
        "project": "ant-notary",
        "build": "makefile",
        "cluster": "global_infrastructure",
        "ports": { "primary": primary, "metrics": to, "bouncer": { "port": 1, "bounces": "metrics" } },
        "tls": { "callers": [] }
    }))
    .unwrap()
}

/// ant-bouncer serving as `files` what `manifest` says, in `role`.
async fn bouncer(files: &TempDir, manifest: AnthillManifest, role: Role) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let files = Files::new(files.path());
    tokio::spawn(async move { ant_bouncer::serve(listener, files, &manifest, role).await });
    address
}

/// A POST of "sent" to `path`, from `client` to the bouncer serving as `server`.
async fn call(
    client: &TempDir,
    server: &str,
    address: SocketAddr,
    path: &str,
) -> reqwest::Response {
    tls::client(&Files::new(client.path()), &address.ip().to_string())
        .unwrap()
        .post(format!("https://{server}:{}{path}", address.port()))
        .body("sent")
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn bouncer_returns_200_forwarding_to_ant_monitor() {
    let ca = Ca::new("test root");
    let files = ca.issue(EXPORTER);
    let address = bouncer(&files, exporter(program().await), Role::Infra).await;

    let res = call(
        &ca.issue("service.ant-monitor.infra"),
        EXPORTER,
        address,
        "/metrics?x=1",
    )
    .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.text().await.unwrap(), "POST /metrics?x=1 sent");
}

/// A metrics port is ant-monitor's alone, whoever else holds a certificate from our roots.
#[tokio::test]
async fn bouncer_returns_403_caller_not_ant_monitor() {
    let ca = Ca::new("test root");
    let files = ca.issue(EXPORTER);
    let address = bouncer(&files, exporter(program().await), Role::Infra).await;

    let res = call(
        &ca.issue("service.ant-on-the-web.prod"),
        EXPORTER,
        address,
        "/metrics",
    )
    .await;

    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

/// In front of a primary port, the bouncer admits the project's own callers, in its role.
#[tokio::test]
async fn bouncer_returns_200_forwarding_a_caller_of_the_project() {
    let ca = Ca::new("test root");
    let files = ca.issue(SITE);
    let address = bouncer(&files, site(program().await, false), Role::Prod).await;

    let res = call(&ca.issue("service.ant-gateway.prod"), SITE, address, "/").await;

    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn bouncer_returns_403_caller_of_the_project_in_another_role() {
    let ca = Ca::new("test root");
    let files = ca.issue(SITE);
    let address = bouncer(&files, site(program().await, false), Role::Prod).await;

    let res = call(&ca.issue("service.ant-gateway.beta"), SITE, address, "/").await;

    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

/// A primary port is no metrics port: ant-monitor is not among a project's callers there.
#[tokio::test]
async fn bouncer_returns_403_ant_monitor_on_a_primary_port() {
    let ca = Ca::new("test root");
    let files = ca.issue(SITE);
    let address = bouncer(&files, site(program().await, false), Role::Prod).await;

    let res = call(
        &ca.issue("service.ant-monitor.infra"),
        SITE,
        address,
        "/metrics",
    )
    .await;

    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

/// A primary port that's also the metrics port admits ant-monitor beside the project's callers.
#[tokio::test]
async fn bouncer_returns_200_forwarding_to_ant_monitor_on_a_primary_metrics_port() {
    let ca = Ca::new("test root");
    let files = ca.issue(SITE);
    let address = bouncer(&files, site(program().await, true), Role::Prod).await;

    let monitor = call(
        &ca.issue("service.ant-monitor.infra"),
        SITE,
        address,
        "/metrics",
    )
    .await;
    let gateway = call(&ca.issue("service.ant-gateway.prod"), SITE, address, "/").await;

    assert_eq!(monitor.status(), StatusCode::OK);
    assert_eq!(gateway.status(), StatusCode::OK);
}

/// In front of the metrics port alone, the bouncer forwards to it, never to the primary port beside
/// it, and admits ant-monitor.
#[tokio::test]
async fn bouncer_returns_200_forwarding_to_the_metrics_port_beside_a_primary_port() {
    let ca = Ca::new("test root");
    let files = ca.issue(CA);
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let address = bouncer(&files, ca_server(closed, program().await), Role::Infra).await;

    let res = call(
        &ca.issue("service.ant-monitor.infra"),
        CA,
        address,
        "/metrics",
    )
    .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.text().await.unwrap(), "POST /metrics sent");
}

/// The program not answering is the bouncer's caller's to see, not a hang or a reset.
#[tokio::test]
async fn bouncer_returns_502_program_not_listening() {
    let ca = Ca::new("test root");
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let files = ca.issue(EXPORTER);
    let address = bouncer(&files, exporter(closed), Role::Infra).await;

    let res = call(
        &ca.issue("service.ant-monitor.infra"),
        EXPORTER,
        address,
        "/metrics",
    )
    .await;

    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
}

/// The program sees the host its caller asked for, as behind nginx: Grafana refuses a script
/// whose Origin isn't the Host.
#[tokio::test]
async fn bouncer_returns_200_forwarding_the_callers_host() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let router = Router::new().fallback(any(|req: Request| async move {
        req.headers()
            .get(http::header::HOST)
            .map(|h| h.to_str().unwrap().to_string())
            .unwrap_or_default()
    }));
    tokio::spawn(async move { axum::serve(listener, router).await });
    let ca = Ca::new("test root");
    let files = ca.issue(SITE);
    let address = bouncer(&files, site(port, false), Role::Prod).await;

    let res = call(&ca.issue("service.ant-gateway.prod"), SITE, address, "/").await;

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.text().await.unwrap(),
        format!("{SITE}:{}", address.port())
    );
}
