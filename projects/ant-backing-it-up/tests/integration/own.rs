//! ant-backing-it-up's port, served as its anthill.json says: its hourly loop posts `/backup` to
//! it as the service itself, and nothing else may.

use std::path::PathBuf;

use ant_library::{
    http,
    identity::service_name,
    serve::serve_mtls,
    tls::{serving_in, Files},
};
use ant_library_test::tls_fixture::Ca;
use axum::{routing::post, Router};
use reqwest::StatusCode;
use tempfile::TempDir;

/// The port as prod's ant-backing-it-up serves it, as `identity`, its only route `/backup`.
async fn port(identity: &TempDir) -> u16 {
    // It serves as prod's, admitting prod's callers.
    unsafe { std::env::set_var("TYPESOFANTS_ENV", "prod") };
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mtls = serving_in(&project, Some(Files::new(identity.path())))
        .unwrap()
        .expect("ant-backing-it-up serves mutual TLS");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let router = Router::new().route("/backup", post(|| async { "backing up" }));
    tokio::spawn(serve_mtls(listener, router, mtls));
    port
}

#[tokio::test]
async fn backup_returns_200_posted_by_ant_backing_it_up_itself() {
    let ca = Ca::new("test root");
    let identity = ca.issue(&service_name("ant-backing-it-up", "prod"));
    let port = port(&identity).await;

    let (client, base) = http::own(port, Some(&Files::new(identity.path()))).unwrap();
    let res = client.post(format!("{base}/backup")).send().await.unwrap();

    assert_eq!(res.status(), StatusCode::OK);
}

/// Anyone else on the LAN with a certificate from the roots can't start a backup.
#[tokio::test]
async fn backup_returns_403_posted_by_another_service() {
    let ca = Ca::new("test root");
    let identity = ca.issue(&service_name("ant-backing-it-up", "prod"));
    let port = port(&identity).await;
    let other = ca.issue(&service_name("ant-on-the-web", "prod"));

    let res = ant_library::tls::client(&Files::new(other.path()), "127.0.0.1")
        .unwrap()
        .post(format!(
            "https://{}:{port}/backup",
            service_name("ant-backing-it-up", "prod")
        ))
        .send()
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}
