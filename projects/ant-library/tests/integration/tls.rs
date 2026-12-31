//! Mutual TLS between `serve_mtls` and `tls::client`, with certificates from a test CA shaped like
//! ant-notary's: a dotted name as the DNS name, its SPIFFE ID as the URI, for servers and clients.

use std::{net::SocketAddr, sync::Arc};

use ant_library::{
    identity,
    metrics::Telemetry,
    serve::{serve_in, serve_mtls},
    tls::{self, Caller, Callers, Files, Mtls},
};
use ant_library_test::tls_fixture::Ca;
use axum::{routing::get, Extension, Router};
use http::StatusCode;
use rustls::pki_types::pem::PemObject;
use tempfile::TempDir;
use tower::ServiceExt;

/// A server whose only route says who called, admitting `callers` in `role`.
async fn server(files: &TempDir, callers: &[&str], role: &str) -> SocketAddr {
    server_of("test-service", files, callers, role).await
}

/// The same, counting its refusals as `service`'s: one test's, since the counts are the process's.
async fn server_of(service: &str, files: &TempDir, callers: &[&str], role: &str) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Router::new().route(
        "/caller",
        get(|Extension(Caller(name)): Extension<Caller>| async move { name }),
    );
    let mtls = Mtls::new(
        service,
        Files::new(files.path()),
        Callers::new(callers.iter().map(|c| c.to_string()).collect(), role),
    );
    tokio::spawn(serve_mtls(listener, router, mtls));
    address
}

async fn call(
    client: &TempDir,
    server_name: &str,
    address: SocketAddr,
) -> Result<reqwest::Response, reqwest::Error> {
    tls::client(&Files::new(client.path()), &address.ip().to_string())
        .unwrap()
        .get(format!("https://{server_name}:{}/caller", address.port()))
        .send()
        .await
}

#[tokio::test]
async fn serve_mtls_returns_200_allowlisted_caller() {
    let ca = Ca::new("test root");
    let server_files = ca.issue("machine.antworker004");
    let address = server(&server_files, &["service.ant-zookeeper", "user.*"], "infra").await;

    let res = call(
        &ca.issue("service.ant-zookeeper.infra"),
        "machine.antworker004",
        address,
    )
    .await
    .unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.text().await.unwrap(), "service.ant-zookeeper.infra");
}

#[tokio::test]
async fn serve_mtls_returns_403_caller_not_allowlisted() {
    let ca = Ca::new("test root");
    let server_files = ca.issue("machine.antworker004");
    let address = server(&server_files, &["service.ant-zookeeper"], "infra").await;

    let res = call(
        &ca.issue("service.ant-on-the-web.infra"),
        "machine.antworker004",
        address,
    )
    .await
    .unwrap();

    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn serve_mtls_returns_403_other_environment_caller() {
    let ca = Ca::new("test root");
    let server_files = ca.issue("service.ant-printing-press.prod");
    let address = server(&server_files, &["service.ant-on-the-web"], "prod").await;

    let res = call(
        &ca.issue("service.ant-on-the-web.beta"),
        "service.ant-printing-press.prod",
        address,
    )
    .await
    .unwrap();

    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

/// A plaintext request never reaches a route.
#[tokio::test]
async fn serve_mtls_closes_a_plaintext_connection() {
    let ca = Ca::new("test root");
    let server_files = ca.issue("machine.antworker004");
    let address = server(&server_files, &["user.*"], "infra").await;

    let res = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(format!("http://{address}/caller"))
        .send()
        .await;

    assert!(res.is_err(), "{res:?}");
}

/// A client that trusts the server but presents no certificate is refused in the handshake.
#[tokio::test]
async fn serve_mtls_refuses_a_client_without_a_certificate() {
    let ca = Ca::new("test root");
    let server_files = ca.issue("machine.antworker004");
    let address = server(&server_files, &["user.*"], "infra").await;
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(rustls::pki_types::CertificateDer::from(ca.root_der()))
        .unwrap();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let client = reqwest::Client::builder()
        .use_preconfigured_tls(config)
        .resolve("machine.antworker004", address)
        .no_proxy()
        .build()
        .unwrap();

    let res = client
        .get(format!(
            "https://machine.antworker004:{}/caller",
            address.port()
        ))
        .send()
        .await;

    assert!(res.is_err(), "{res:?}");
}

/// A certificate from another CA is no caller of ours.
#[tokio::test]
async fn serve_mtls_refuses_a_client_from_other_roots() {
    let ca = Ca::new("test root");
    let server_files = ca.issue("machine.antworker004");
    let address = server(&server_files, &["user.*"], "infra").await;
    let other = Ca::new("other root");
    let client = other.issue("user.kaspar");
    // It trusts our server, but its certificate is the other CA's.
    std::fs::copy(
        server_files.path().join(identity::ROOTS_FILE),
        client.path().join(identity::ROOTS_FILE),
    )
    .unwrap();

    let res = call(&client, "machine.antworker004", address).await;

    assert!(res.is_err(), "{res:?}");
}

/// The address answered, but its certificate names someone else.
#[tokio::test]
async fn tls_client_refuses_a_server_naming_another_identity() {
    let ca = Ca::new("test root");
    let server_files = ca.issue("machine.antworker005");
    let address = server(&server_files, &["user.*"], "infra").await;

    let res = call(&ca.issue("user.kaspar"), "machine.antworker004", address).await;

    assert!(res.is_err(), "{res:?}");
}

/// `ah` and ant-zookeeper write their own files in place when they mint again; the next
/// handshake presents them, with no restart.
#[tokio::test]
async fn serve_mtls_presents_a_replaced_certificate_without_restarting() {
    let ca = Ca::new("test root");
    let server_files = ca.issue("machine.antworker004");
    let address = server(&server_files, &["user.*"], "infra").await;
    let client = ca.issue("user.kaspar");
    assert_eq!(
        call(&client, "machine.antworker004", address)
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    ca.issue_into("machine.renamed", server_files.path());

    let res = call(&client, "machine.renamed", address).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(call(&client, "machine.antworker004", address)
        .await
        .is_err());
}

/// ant-identity publishes each renewal as a new generation; the next handshake presents it, with
/// no restart.
#[tokio::test]
async fn serve_mtls_presents_a_published_certificate_without_restarting() {
    let ca = Ca::new("test root");
    let issued = ca.issue("machine.antworker004");
    let published = TempDir::new().unwrap();
    tls::publish(issued.path(), published.path()).unwrap();
    let address = server(&published, &["user.*"], "infra").await;
    let client = ca.issue("user.kaspar");
    assert_eq!(
        call(&client, "machine.antworker004", address)
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    ca.issue_into("machine.renewed", issued.path());
    tls::publish(issued.path(), published.path()).unwrap();

    let res = call(&client, "machine.renewed", address).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(call(&client, "machine.antworker004", address)
        .await
        .is_err());
}

fn read(dir: &std::path::Path, file: &str) -> Vec<u8> {
    std::fs::read(dir.join(file)).unwrap()
}

const FILES: [&str; 3] = [
    identity::CERTIFICATE_FILE,
    identity::KEY_FILE,
    identity::ROOTS_FILE,
];

/// The directory `generation` names, which holds the files it was published with.
fn generation(published: &std::path::Path) -> std::path::PathBuf {
    let name = std::fs::read_to_string(published.join(tls::GENERATION_FILE)).unwrap();
    published.join(tls::GENERATIONS_DIR).join(name.trim())
}

/// Readers find the files where they always were, and those `generation` names, all from one
/// issuance.
#[test]
fn publish_writes_the_files_where_readers_read_them() {
    let ca = Ca::new("test root");
    let issued = ca.issue("service.ant-sawmill.infra");
    let published = TempDir::new().unwrap();

    assert!(tls::publish(issued.path(), published.path()).unwrap());

    for file in FILES {
        assert_eq!(
            read(published.path(), file),
            read(issued.path(), file),
            "{file}"
        );
        assert_eq!(
            read(&generation(published.path()), file),
            read(issued.path(), file),
            "{file}"
        );
    }
}

/// spiffe-helper writes the files again each time its unit starts, as in a deploy: readers
/// reload only for a new certificate.
#[test]
fn publish_of_the_same_files_publishes_nothing() {
    let ca = Ca::new("test root");
    let issued = ca.issue("service.ant-sawmill.infra");
    let published = TempDir::new().unwrap();
    tls::publish(issued.path(), published.path()).unwrap();
    let before = std::fs::metadata(published.path().join(tls::GENERATION_FILE)).unwrap();

    assert!(!tls::publish(issued.path(), published.path()).unwrap());

    let after = std::fs::metadata(published.path().join(tls::GENERATION_FILE)).unwrap();
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
}

/// A reader that resolved the generation before keeps reading it whole, and older ones go.
#[test]
fn publish_keeps_the_generation_before_and_removes_older_ones() {
    let ca = Ca::new("test root");
    let issued = ca.issue("first.example");
    let published = TempDir::new().unwrap();
    tls::publish(issued.path(), published.path()).unwrap();
    ca.issue_into("second.example", issued.path());
    tls::publish(issued.path(), published.path()).unwrap();
    let second = Files::new(published.path()).resolved().unwrap();

    ca.issue_into("third.example", issued.path());
    tls::publish(issued.path(), published.path()).unwrap();

    assert_eq!(second.name().unwrap(), "second.example");
    assert_eq!(
        Files::new(published.path()).name().unwrap(),
        "third.example"
    );
    let mut generations: Vec<_> = std::fs::read_dir(published.path().join(tls::GENERATIONS_DIR))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    generations.sort();
    let mut kept = vec![second.dir().to_path_buf(), generation(published.path())];
    kept.sort();
    assert_eq!(
        generations
            .iter()
            .map(|dir| dir.canonicalize().unwrap())
            .collect::<Vec<_>>(),
        kept.iter()
            .map(|dir| dir.canonicalize().unwrap())
            .collect::<Vec<_>>()
    );
}

/// A host's directory from before generations, the files spiffe-helper wrote straight into it.
#[test]
fn publish_replaces_files_written_in_place() {
    let ca = Ca::new("test root");
    let published = ca.issue("old.example");
    let issued = ca.issue("new.example");

    tls::publish(issued.path(), published.path()).unwrap();

    assert_eq!(Files::new(published.path()).name().unwrap(), "new.example");
}

#[test]
fn files_name_is_the_certificates_dotted_name() {
    let ca = Ca::new("test root");
    let files = ca.issue("service.ant-zookeeper.infra");

    assert_eq!(
        Files::new(files.path()).name().unwrap(),
        "service.ant-zookeeper.infra"
    );
}

/// What every service serves at /metrics, from this process's counts.
async fn metrics() -> String {
    let res = Telemetry::new("ant-library-test")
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

/// A client that trusts the server but has no certificate of ours, by the reason it was refused.
#[tokio::test]
async fn serve_mtls_counts_a_handshake_failure_by_its_reason() {
    let ca = Ca::new("test root");
    let server_files = ca.issue("machine.antworker004");
    let address = server_of("counts-a-failure", &server_files, &["user.*"], "infra").await;
    let client = Ca::new("other root").issue("user.kaspar");
    std::fs::copy(
        server_files.path().join(identity::ROOTS_FILE),
        client.path().join(identity::ROOTS_FILE),
    )
    .unwrap();

    assert!(call(&client, "machine.antworker004", address)
        .await
        .is_err());

    let metrics = metrics().await;
    assert!(
        metrics.contains(
            r#"ant_tls_handshake_failures_total{service="counts-a-failure",reason="unknown_ca"} 1"#
        ),
        "{metrics}"
    );
}

/// A caller whose handshake passed but who isn't in `tls.callers`, answered 403.
#[tokio::test]
async fn serve_mtls_counts_a_denied_caller() {
    let ca = Ca::new("test root");
    let server_files = ca.issue("machine.antworker004");
    let address = server_of(
        "counts-a-denial",
        &server_files,
        &["service.ant-zookeeper"],
        "infra",
    )
    .await;

    let res = call(
        &ca.issue("service.ant-on-the-web.infra"),
        "machine.antworker004",
        address,
    )
    .await
    .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let metrics = metrics().await;
    assert!(
        metrics.contains(
            r#"ant_tls_denied_total{service="counts-a-denial",caller="service.ant-on-the-web.infra"} 1"#
        ),
        "{metrics}"
    );
}

/// What a port serves, read by dialing it, so a program that didn't reload its files shows.
#[tokio::test]
async fn served_is_the_certificate_a_server_presents() {
    let ca = Ca::new("test root");
    let server_files = ca.issue("machine.antworker004");
    let address = server(&server_files, &["user.*"], "infra").await;
    let caller = ca.issue("machine.antworker005");
    let client = Files::new(caller.path());

    let served = tls::served(&client, address).await.unwrap();
    assert_eq!(
        tls::name_of(&served).as_deref(),
        Some("machine.antworker004")
    );

    ca.issue_into("machine.renamed", server_files.path());

    let served = tls::served(&client, address).await.unwrap();
    assert_eq!(tls::name_of(&served).as_deref(), Some("machine.renamed"));
}

#[test]
fn validity_is_when_the_certificate_was_issued_and_expires() {
    let ca = Ca::new("test root");
    let files = ca.issue("service.ant-zookeeper.infra");
    let certificate = rustls::pki_types::CertificateDer::from_pem_file(
        files.path().join(identity::CERTIFICATE_FILE),
    )
    .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;

    let (issued, expires) = tls::validity(&certificate).unwrap();

    assert!((now - 60..=now + 60).contains(&issued), "{issued} vs {now}");
    assert!(
        (now + 86_400 - 60..=now + 86_400 + 60).contains(&expires),
        "{expires} vs {now}"
    );
}

/// ant-host-agent reads every service's certificate each minute as its machine, which few
/// services admit: a caller that asks for nothing is refused nothing.
#[tokio::test]
async fn served_counts_no_denial() {
    let ca = Ca::new("test root");
    let server_files = ca.issue("service.ant-on-the-web.prod");
    let address = server_of(
        "reads-count-no-denial",
        &server_files,
        &["service.ant-zookeeper"],
        "prod",
    )
    .await;
    let caller = ca.issue("machine.antworker004");

    tls::served(&Files::new(caller.path()), address)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    let metrics = metrics().await;
    assert!(
        !metrics.contains(r#"service="reads-count-no-denial""#),
        "{metrics}"
    );
}

/// An installation's directory, as ant-host-agent makes one, with an anthill.json whose tls is
/// `tls`.
fn installation(tls: serde_json::Value) -> TempDir {
    let dir = TempDir::new().unwrap();
    let mut manifest = serde_json::json!({
        "project": "ant-printing-press",
        "build": "makefile",
        "archetype": "webservice",
        "cluster": "global_infrastructure",
        "ports": { "primary": 3251 },
    });
    if !tls.is_null() {
        manifest["tls"] = tls;
    }
    std::fs::write(dir.path().join("anthill.json"), manifest.to_string()).unwrap();
    dir
}

/// `serve_in` on a port of its own, from `installation`, as `identity`.
async fn serve_installation(installation: &TempDir, identity: Option<&TempDir>) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Router::new().route(
        "/caller",
        get(|caller: Option<Extension<Caller>>| async move {
            caller.map_or("anyone".to_string(), |Extension(Caller(name))| name)
        }),
    );
    let (dir, files) = (
        installation.path().to_path_buf(),
        identity.map(|dir| Files::new(dir.path())),
    );
    tokio::spawn(async move { serve_in(listener, router, &dir, files).await });
    address
}

/// A webservice whose anthill.json names callers serves them mutual TLS, as its identity.
#[tokio::test]
async fn serve_in_returns_200_over_mtls_to_a_caller_its_manifest_admits() {
    let ca = Ca::new("test root");
    let identity = ca.issue("service.ant-printing-press.infra");
    let installation = installation(serde_json::json!({ "callers": ["service.ant-on-the-web"] }));
    let address = serve_installation(&installation, Some(&identity)).await;

    let res = call(
        &ca.issue("service.ant-on-the-web.infra"),
        "service.ant-printing-press.infra",
        address,
    )
    .await
    .unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.text().await.unwrap(), "service.ant-on-the-web.infra");
}

/// One whose identity is only for its own calls, `"callers": []`, serves plain HTTP.
#[tokio::test]
async fn serve_in_returns_200_over_plain_http_without_callers() {
    let ca = Ca::new("test root");
    let identity = ca.issue("service.ant-printing-press.infra");
    let installation = installation(serde_json::json!({ "callers": [] }));
    let address = serve_installation(&installation, Some(&identity)).await;

    let res = reqwest::get(format!("http://{address}/caller"))
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.text().await.unwrap(), "anyone");
}

/// And so does one without an identity, as in `ah dev`.
#[tokio::test]
async fn serve_in_returns_200_over_plain_http_without_an_identity() {
    let installation = installation(serde_json::json!({ "callers": ["service.ant-on-the-web"] }));
    let address = serve_installation(&installation, None).await;

    let res = reqwest::get(format!("http://{address}/caller"))
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.text().await.unwrap(), "anyone");
}

/// A service's metrics on a port of their own, as `identity`.
async fn serve_metrics(identity: Option<&TempDir>) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    Telemetry::new("ant-printing-press")
        .serve_on(listener, identity.map(|dir| Files::new(dir.path())));
    address
}

async fn scrape(client: &TempDir, server_name: &str, address: SocketAddr) -> reqwest::Response {
    tls::client(&Files::new(client.path()), &address.ip().to_string())
        .unwrap()
        .get(format!("https://{server_name}:{}/metrics", address.port()))
        .send()
        .await
        .unwrap()
}

/// Prometheus, global infrastructure, scrapes every role's services as its identity.
#[tokio::test]
async fn metrics_returns_200_over_mtls_to_ant_monitor() {
    let ca = Ca::new("test root");
    let identity = ca.issue("service.ant-printing-press.beta");
    let address = serve_metrics(Some(&identity)).await;

    let res = scrape(
        &ca.issue("service.ant-monitor.infra"),
        "service.ant-printing-press.beta",
        address,
    )
    .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.text().await.unwrap().contains("ant_printing_press_"));
}

/// Nothing but Prometheus reads a service's metrics, even its own callers.
#[tokio::test]
async fn metrics_returns_403_to_anyone_but_ant_monitor() {
    let ca = Ca::new("test root");
    let identity = ca.issue("service.ant-printing-press.beta");
    let address = serve_metrics(Some(&identity)).await;

    for caller in [
        "service.ant-on-the-web.beta",
        "service.ant-monitor.beta",
        "user.kasparpoland",
    ] {
        let res = scrape(
            &ca.issue(caller),
            "service.ant-printing-press.beta",
            address,
        )
        .await;

        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{caller}");
    }
}

/// A plaintext scrape of a service with an identity gets nothing.
#[tokio::test]
async fn metrics_closes_a_plaintext_connection_with_an_identity() {
    let ca = Ca::new("test root");
    let identity = ca.issue("service.ant-printing-press.beta");
    let address = serve_metrics(Some(&identity)).await;

    let res = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(format!("http://{address}/metrics"))
        .send()
        .await;

    assert!(res.is_err(), "{res:?}");
}

/// Without an identity, as in `ah dev`, metrics are plain HTTP.
#[tokio::test]
async fn metrics_returns_200_over_plain_http_without_an_identity() {
    let address = serve_metrics(None).await;

    let res = reqwest::get(format!("http://{address}/metrics"))
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::OK);
}
