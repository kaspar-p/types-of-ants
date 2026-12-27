//! Mutual TLS between `serve_mtls` and `tls::client`, with certificates from a test CA shaped like
//! ant-notary's: a dotted name as the DNS name, its SPIFFE ID as the URI, for servers and clients.

use std::{net::SocketAddr, sync::Arc};

use ant_library::{
    identity,
    serve::serve_mtls,
    tls::{self, Caller, Callers, Files, Mtls},
};
use ant_library_test::tls_fixture::Ca;
use axum::{routing::get, Extension, Router};
use http::StatusCode;
use tempfile::TempDir;

/// A server whose only route says who called, admitting `callers` in `role`.
async fn server(files: &TempDir, callers: &[&str], role: &str) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Router::new().route(
        "/caller",
        get(|Extension(Caller(name)): Extension<Caller>| async move { name }),
    );
    let mtls = Mtls::new(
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

/// spiffe-helper renames new files over the old ones every 2 days; the next handshake presents
/// them, with no restart.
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

#[test]
fn files_name_is_the_certificates_dotted_name() {
    let ca = Ca::new("test root");
    let files = ca.issue("service.ant-zookeeper.infra");

    assert_eq!(
        Files::new(files.path()).name().unwrap(),
        "service.ant-zookeeper.infra"
    );
}
