use std::fs;

use ant_host_agent::certificates::Certificates;
use ant_library::{
    identity,
    metrics::Telemetry,
    serve::serve_mtls,
    tls::{self, Callers, Files, Mtls},
};
use ant_library_test::tls_fixture::Ca;
use base64::Engine;
use rustls::pki_types::{pem::PemObject, CertificateDer};
use tower::ServiceExt;

use crate::fixture::TestFixture;

/// What ant-host-agent serves at /metrics with `certificates` registered.
async fn metrics(certificates: &Certificates) -> String {
    let mut telemetry = Telemetry::new("ant-host-agent");
    telemetry
        .register_shared(|registry| registry.register_collector(Box::new(certificates.clone())));
    let res = telemetry
        .metrics_router()
        .oneshot(
            http::Request::get("/metrics")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    String::from_utf8(body.to_vec()).unwrap()
}

fn certificate(dir: &std::path::Path) -> CertificateDer<'static> {
    CertificateDer::from_pem_file(dir.join(identity::CERTIFICATE_FILE)).unwrap()
}

/// Every identity's files on the host and the SPIRE agent's own certificate, with when each was
/// issued and expires, and the roots the host holds.
#[tokio::test]
async fn certificates_are_every_identity_on_the_host_and_its_roots() {
    let fixture =
        TestFixture::new("certificates_are_every_identity_on_the_host_and_its_roots").await;
    let ca = Ca::new("test root");
    let tls_dir = fixture.credstore_dir.join("ant-on-the-web").join("tls");
    fs::create_dir_all(&tls_dir).unwrap();
    ca.issue_into("service.ant-on-the-web.prod", &tls_dir);
    let agent = ca.issue("spire-agent");
    let agent_data = fixture.test_root_dir.join("agent-data.json");
    fs::write(
        &agent_data,
        serde_json::json!({
            // spire-agent 1.16.0's storage.go: each certificate PEM, base64 in JSON as [][]byte.
            "svid": [base64::engine::general_purpose::STANDARD.encode(
                fs::read_to_string(agent.path().join(identity::CERTIFICATE_FILE)).unwrap(),
            )],
        })
        .to_string(),
    )
    .unwrap();
    let certificates = Certificates::new(
        fixture.credstore_dir.clone(),
        fixture.install_root_dir.clone(),
        agent_data,
    );

    certificates.refresh().await;

    let metrics = metrics(&certificates).await;
    let (issued, expires) = tls::validity(&certificate(&tls_dir)).unwrap();
    assert!(
        metrics.contains(&format!(
            r#"ant_tls_certificate_expiry_timestamp_seconds{{identity="service.ant-on-the-web.prod",service="ant-on-the-web",source="file"}} {expires}"#
        )),
        "{metrics}"
    );
    assert!(
        metrics.contains(&format!(
            r#"ant_tls_certificate_issued_timestamp_seconds{{identity="service.ant-on-the-web.prod",service="ant-on-the-web",source="file"}} {issued}"#
        )),
        "{metrics}"
    );
    assert!(
        metrics.contains(r#"{identity="spire-agent",service="ant-notary-agent",source="file"}"#),
        "{metrics}"
    );
    let root = CertificateDer::from(ca.root_der());
    let (_, root_expires) = tls::validity(&root).unwrap();
    assert!(
        metrics.contains(&format!(
            r#"ant_tls_roots{{fingerprint="{}"}} {root_expires}"#,
            tls::fingerprint(&root)
        )),
        "{metrics}"
    );
}

/// The served certificate the agent reads of ant-on-the-web, serving mutual TLS as the
/// anthill.json `manifest(port)` says, on a port of the test's.
async fn served_as(test: &str, manifest: fn(u16) -> String) -> (String, i64) {
    let fixture = TestFixture::new(test).await;
    let ca = Ca::new("test root");
    let agent_tls = fixture
        .credstore_dir
        .join(identity::MACHINE_SERVICE_ID)
        .join("tls");
    fs::create_dir_all(&agent_tls).unwrap();
    ca.issue_into("machine.antworker004", &agent_tls);
    let served = ca.issue("service.ant-on-the-web.prod");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(serve_mtls(
        listener,
        axum::Router::new(),
        Mtls::new(
            "ant-on-the-web",
            Files::new(served.path()),
            Callers::new(vec![], "prod"),
        ),
    ));
    let current = fixture
        .install_root_dir
        .join("ant-on-the-web")
        .join("current");
    fs::create_dir_all(&current).unwrap();
    fs::write(current.join("anthill.json"), manifest(port)).unwrap();
    let certificates = Certificates::new(
        fixture.credstore_dir.clone(),
        fixture.install_root_dir.clone(),
        fixture.test_root_dir.join("agent-data.json"),
    );

    certificates.refresh().await;

    let (_, expires) = tls::validity(&certificate(served.path())).unwrap();
    (metrics(&certificates).await, expires)
}

/// What each service with an identity serves on its port, read as the agent, so one that didn't
/// reload its files shows beside them.
#[tokio::test]
async fn certificates_are_what_each_service_serves() {
    let (metrics, expires) = served_as("certificates_are_what_each_service_serves", |port| {
        format!(
            r#"{{
                "project": "ant-on-the-web",
                "build": "makefile",
                "tls": {{ "callers": ["user.*"] }},
                "ports": {{ "primary": {port} }}
            }}"#
        )
    })
    .await;

    assert!(
        metrics.contains(&format!(
            r#"ant_tls_certificate_expiry_timestamp_seconds{{identity="service.ant-on-the-web.prod",service="ant-on-the-web",source="served"}} {expires}"#
        )),
        "{metrics}"
    );
}

/// ant-bouncer serves the identity for a program that can't, even one only ant-monitor calls.
#[tokio::test]
async fn certificates_are_what_each_bouncer_serves() {
    let (metrics, expires) = served_as("certificates_are_what_each_bouncer_serves", |port| {
        format!(
            r#"{{
                "project": "ant-on-the-web",
                "build": "makefile",
                "tls": {{ "callers": [] }},
                "ports": {{ "metrics": 1, "bouncer": {{ "port": {port}, "bounces": "metrics" }} }}
            }}"#
        )
    })
    .await;

    assert!(
        metrics.contains(&format!(
            r#"ant_tls_certificate_expiry_timestamp_seconds{{identity="service.ant-on-the-web.prod",service="ant-on-the-web",source="served"}} {expires}"#
        )),
        "{metrics}"
    );
}
