use ant_library::sd::{
    writer::{Registration, ServiceDiscoveryWriter},
    Role,
};
use ant_library_test::consul_fixture::ConsulFixture;
use ant_zookeeper::consul::{Consul, RegisteredDatabase};

async fn register(
    writer: &ServiceDiscoveryWriter,
    service: &str,
    port: u16,
    role: Role,
    archetype: &str,
) {
    writer
        .register_local_service(
            service,
            port,
            role,
            Registration {
                archetype: Some(archetype),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

/// The databases ant-host-agent registered in one environment, as the silo's step reads them:
/// another role's, and a service of another archetype, aren't.
#[tokio::test]
async fn databases_are_the_roles_postgres_services() {
    let consul = ConsulFixture::new().await;
    let writer = ServiceDiscoveryWriter::new(consul.port());
    register(&writer, "ant-data-farm", 7000, Role::Beta, "postgres").await;
    register(&writer, "ant-data-silo", 3279, Role::Beta, "postgres").await;
    register(&writer, "ant-archive-db", 3257, Role::Prod, "postgres").await;
    register(&writer, "ant-on-the-web", 3231, Role::Beta, "webservice").await;
    let client = Consul::new(vec![format!("http://localhost:{}", consul.port())]);

    let mut databases = client.databases(Role::Beta).await.unwrap();
    databases.sort_by(|a, b| a.project.cmp(&b.project));

    let projects: Vec<(&str, u16)> = databases
        .iter()
        .map(|d: &RegisteredDatabase| (d.project.as_str(), d.port))
        .collect();
    assert_eq!(
        projects,
        vec![("ant-data-farm", 7000), ("ant-data-silo", 3279)]
    );
    assert!(databases.iter().all(|d| !d.address.is_empty()));
}

/// How a host's ant-host-agent is reached, by the scheme it registered: https once it serves mutual
/// TLS, none on a host without it.
#[tokio::test]
async fn scheme_is_the_hosts_registered_scheme() {
    let consul = ConsulFixture::new().await;
    let writer = ServiceDiscoveryWriter::new(consul.port());
    writer
        .register_local_service(
            "ant-host-agent",
            3232,
            Role::Infra,
            Registration {
                archetype: Some("webservice"),
                tls: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    register(&writer, "ant-on-the-web", 3231, Role::Prod, "webservice").await;
    let client = Consul::new(vec![format!("http://localhost:{}", consul.port())]);

    assert_eq!(
        client
            .scheme("ant-host-agent", "test-node1")
            .await
            .unwrap()
            .as_deref(),
        Some("https")
    );
    assert_eq!(
        client
            .scheme("ant-on-the-web", "test-node1")
            .await
            .unwrap()
            .as_deref(),
        Some("http")
    );
    assert_eq!(
        client.scheme("ant-host-agent", "antworker009").await.unwrap(),
        None
    );
}
