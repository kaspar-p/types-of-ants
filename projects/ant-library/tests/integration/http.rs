//! `http::Client` calling a service it finds in Consul: over mutual TLS when the service registered
//! `https`, as the caller's identity, and over plain HTTP when it registered `http`.

use std::{net::SocketAddr, sync::Arc};

use ant_library::{
    http,
    sd::{
        reader::ServiceDiscovery,
        writer::{Registration, ServiceDiscoveryWriter},
        Role,
    },
    serve::{serve, serve_mtls},
    tls::{Caller, Callers, Files, Mtls},
};
use ant_library_test::{consul_fixture::ConsulFixture, tls_fixture::Ca};
use axum::{routing::get, Extension, Router};
use reqwest::StatusCode;
use tempfile::TempDir;

/// A server whose only route says who called, admitting `callers` in prod.
async fn mtls_server(files: &TempDir, callers: &[&str]) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Router::new().route(
        "/caller",
        get(|Extension(Caller(name)): Extension<Caller>| async move { name }),
    );
    let mtls = Mtls::new(
        "test-callee",
        Files::new(files.path()),
        Callers::new(callers.iter().map(|c| c.to_string()).collect(), "prod"),
    );
    tokio::spawn(serve_mtls(listener, router, mtls));
    address
}

async fn plain_server() -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Router::new().route("/caller", get(|| async { "anyone" }));
    tokio::spawn(serve(listener, router));
    address
}

/// Registers `service` on this host at `port`, as a webservice serving mutual TLS or not.
async fn register(consul: &ConsulFixture, service: &str, port: u16, tls: bool) {
    ServiceDiscoveryWriter::new(consul.port())
        .register_local_service(
            service,
            port,
            Role::Prod,
            Registration {
                archetype: Some("webservice"),
                tls,
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

async fn get_caller(client: &http::Client) -> Result<(StatusCode, String), http::Error> {
    let res = client
        .get("/caller")
        .await?
        .send()
        .await
        .map_err(http::Error::Request)?;
    let status = res.status();
    Ok((status, res.text().await.map_err(http::Error::Request)?))
}

#[tokio::test]
async fn http_client_returns_200_as_its_identity_to_an_https_service() {
    let consul = ConsulFixture::new().await;
    let ca = Ca::new("test root");
    let callee = ca.issue("service.test-callee.prod");
    let address = mtls_server(&callee, &["service.test-caller"]).await;
    register(&consul, "test-callee", address.port(), true).await;

    let caller = ca.issue("service.test-caller.prod");
    let sd = Arc::new(ServiceDiscovery::new(consul.port(), Role::Prod));
    let client = http::Client::new(sd, "test-callee", Some(Files::new(caller.path())));

    assert_eq!(
        get_caller(&client).await.unwrap(),
        (StatusCode::OK, "service.test-caller.prod".to_string())
    );
}

#[tokio::test]
async fn http_client_returns_200_without_an_identity_to_an_http_service() {
    let consul = ConsulFixture::new().await;
    let address = plain_server().await;
    register(&consul, "test-callee", address.port(), false).await;

    let sd = Arc::new(ServiceDiscovery::new(consul.port(), Role::Prod));
    let client = http::Client::new(sd, "test-callee", None);

    assert_eq!(
        get_caller(&client).await.unwrap(),
        (StatusCode::OK, "anyone".to_string())
    );
}

#[tokio::test]
async fn http_client_refuses_an_https_service_naming_another_identity() {
    let consul = ConsulFixture::new().await;
    let ca = Ca::new("test root");
    // Something else answering at the address Consul has for test-callee.
    let other = ca.issue("service.other.prod");
    let address = mtls_server(&other, &["service.test-caller"]).await;
    register(&consul, "test-callee", address.port(), true).await;

    let caller = ca.issue("service.test-caller.prod");
    let sd = Arc::new(ServiceDiscovery::new(consul.port(), Role::Prod));
    let client = http::Client::new(sd, "test-callee", Some(Files::new(caller.path())));

    assert!(matches!(
        get_caller(&client).await,
        Err(http::Error::Request(_))
    ));
}

#[tokio::test]
async fn http_client_without_an_identity_refuses_an_https_service() {
    let consul = ConsulFixture::new().await;
    let ca = Ca::new("test root");
    let callee = ca.issue("service.test-callee.prod");
    let address = mtls_server(&callee, &["service.test-caller"]).await;
    register(&consul, "test-callee", address.port(), true).await;

    let sd = Arc::new(ServiceDiscovery::new(consul.port(), Role::Prod));
    let client = http::Client::new(sd, "test-callee", None);

    assert!(matches!(
        get_caller(&client).await,
        Err(http::Error::NoIdentity(_))
    ));
}

#[tokio::test]
async fn http_client_returns_200_from_a_databases_https_hand() {
    let consul = ConsulFixture::new().await;
    let ca = Ca::new("test root");
    // A hand serves as its database's identity.
    let database = ca.issue("service.test-db.prod");
    let address = mtls_server(&database, &["service.test-caller"]).await;
    ServiceDiscoveryWriter::new(consul.port())
        .register_local_service(
            "test-db",
            5432,
            Role::Prod,
            Registration {
                archetype: Some("postgres"),
                hand_port: Some(address.port()),
                tls: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let caller = ca.issue("service.test-caller.prod");
    let sd = Arc::new(ServiceDiscovery::new(consul.port(), Role::Prod));
    let client = http::Client::hand(sd, "test-db", Some(Files::new(caller.path())));

    assert_eq!(
        get_caller(&client).await.unwrap(),
        (StatusCode::OK, "service.test-caller.prod".to_string())
    );
}
