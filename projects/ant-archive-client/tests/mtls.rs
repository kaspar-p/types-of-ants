//! An ant-archive serving mutual TLS takes a client only by its certificate.

use std::sync::Arc;

use ant_archive_client::AntArchiveClient;
use ant_library::{
    sd::{
        Role,
        reader::ServiceDiscovery,
        writer::{Registration, ServiceDiscoveryWriter},
    },
    serve::serve_mtls,
    tls::{Callers, Files, Mtls},
};
use ant_library_test::{consul_fixture::ConsulFixture, tls_fixture::Ca};
use axum::{Router, routing::put};

#[tokio::test]
async fn put_object_returns_201_as_its_identity_to_an_mtls_archive() {
    let ca = Ca::new("test root");
    let archive = ca.issue("service.ant-archive.prod");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new().route(
        "/o/{bucket}/{*key}",
        put(|| async { axum::http::StatusCode::CREATED }),
    );
    let mtls = Mtls::new(
        "ant-archive",
        Files::new(archive.path()),
        Callers::new(vec!["service.ant-backing-it-up".to_string()], "prod"),
    );
    tokio::spawn(serve_mtls(listener, app, mtls));

    let consul = ConsulFixture::new().await;
    ServiceDiscoveryWriter::new(consul.port())
        .register_local_service(
            "ant-archive",
            port,
            Role::Prod,
            Registration {
                archetype: Some("webservice"),
                tls: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let caller = ca.issue("service.ant-backing-it-up.prod");
    let client = AntArchiveClient::new(
        Arc::new(ServiceDiscovery::new(consul.port(), Role::Prod)),
        "a-token",
        Some(Files::new(caller.path())),
    );
    client
        .put_object(
            "b-test",
            "backups/a.sql",
            futures::stream::iter([Ok::<_, std::io::Error>(bytes::Bytes::from_static(
                b"select 1;",
            ))]),
            9,
        )
        .await
        .unwrap();
}
