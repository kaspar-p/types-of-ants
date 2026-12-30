use std::{collections::HashMap, time::Duration};

use ant_library::sd::{
    reader::ServiceDiscovery,
    writer::{MetricsEndpoint, Registration, ServiceDiscoveryWriter},
    Role,
};
use ant_library_test::consul_fixture::ConsulFixture;
use tokio::test;
use tracing_test::traced_test;

#[test]
#[traced_test]
async fn service_discovery_finds_no_service() {
    let consul = ConsulFixture::new().await;

    let sd = ServiceDiscovery::new(consul.port(), Role::Prod);

    let endpoint = sd.resolve("ant-matchmaker").await;

    assert!(endpoint.is_none());
}

#[test]
#[traced_test]
async fn service_discovery_finds_service_if_writer_before_reader() {
    let consul = ConsulFixture::new().await;

    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_local_service("ant-matchmaker", 20012, Role::Prod, Registration::default())
        .await
        .unwrap();

    let sd = ServiceDiscovery::new(consul.port(), Role::Prod);

    let endpoint = sd.resolve("ant-matchmaker").await.unwrap();

    assert_eq!(endpoint.address, "127.0.0.1");
    assert_eq!(endpoint.port, 20012);
}

/// Discovery the way the laptop has it: no agent of its own, so it asks a server's, at a name
/// only the client it's given can reach, as only the laptop's mTLS client reaches
/// service.ant-matchmaker.infra.
fn sd_at_an_address(consul: &ConsulFixture) -> ServiceDiscovery {
    let name = "consul.ant-matchmaker.test";
    let client = reqwest::Client::builder()
        .resolve(name, ([127, 0, 0, 1], consul.port()).into())
        .build()
        .unwrap();

    ServiceDiscovery::at(
        format!("http://{name}:{}", consul.port()),
        client,
        Role::Prod,
    )
}

#[test]
#[traced_test]
async fn service_discovery_at_an_address_finds_its_services() {
    let consul = ConsulFixture::new().await;
    ServiceDiscoveryWriter::new(consul.port())
        .register_local_service("ant-on-the-web", 20033, Role::Prod, Registration::default())
        .await
        .unwrap();

    let sd = sd_at_an_address(&consul);

    let endpoint = sd.resolve("ant-on-the-web").await.unwrap();
    assert_eq!(endpoint.port, 20033);
}

/// `ah curl` reads the catalog for the instance's scheme.
#[test]
#[traced_test]
async fn service_discovery_at_an_address_lists_the_catalog() {
    let consul = ConsulFixture::new().await;
    ServiceDiscoveryWriter::new(consul.port())
        .register_local_service("ant-host-agent", 20034, Role::Prod, Registration::default())
        .await
        .unwrap();

    let sd = sd_at_an_address(&consul);

    let instances = sd.resolve_catalog("ant-host-agent").await.unwrap();
    assert_eq!(
        instances.iter().map(|i| i.port).collect::<Vec<_>>(),
        vec![20034]
    );
}

#[test]
#[traced_test]
async fn service_discovery_at_an_address_finds_a_databases_hand() {
    let consul = ConsulFixture::new().await;
    ServiceDiscoveryWriter::new(consul.port())
        .register_local_service(
            "ant-data-farm",
            20035,
            Role::Prod,
            Registration {
                archetype: Some("postgres"),
                hand_port: Some(20036),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let sd = sd_at_an_address(&consul);

    let hand = sd.resolve_hand("ant-data-farm").await.unwrap().unwrap();
    assert_eq!(hand.port, 20036);
}

#[test]
#[traced_test]
async fn service_discovery_at_an_address_lists_its_roles_databases() {
    let consul = ConsulFixture::new().await;
    ServiceDiscoveryWriter::new(consul.port())
        .register_local_service(
            "ant-data-farm",
            20037,
            Role::Prod,
            Registration {
                archetype: Some("postgres"),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let sd = sd_at_an_address(&consul);

    assert_eq!(
        sd.databases().await.unwrap(),
        vec!["ant-data-farm".to_string()]
    );
}

#[test]
#[traced_test]
async fn service_discovery_finds_if_reader_before_writer() {
    let consul = ConsulFixture::new().await;

    let sd = ServiceDiscovery::new(consul.port(), Role::Prod);

    let endpoint = sd.resolve("ant-matchmaker").await;
    assert!(endpoint.is_none());

    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_local_service("ant-matchmaker", 20013, Role::Prod, Registration::default())
        .await
        .unwrap();

    // Give the refresher task some time to refresh the cache in the background!
    tokio::time::sleep(Duration::from_millis(1000)).await;

    let endpoint = sd.resolve("ant-matchmaker").await.unwrap();

    assert_eq!(endpoint.address, "127.0.0.1");
    assert_eq!(endpoint.port, 20013);
}

#[test]
#[traced_test]
async fn service_discovery_finds_nothing_when_removed() {
    let consul = ConsulFixture::new().await;

    let sd = ServiceDiscovery::new(consul.port(), Role::Prod);

    let endpoint = sd.resolve("ant-matchmaker").await;
    assert!(endpoint.is_none());

    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_local_service("ant-matchmaker", 20013, Role::Prod, Registration::default())
        .await
        .unwrap();

    // Give the refresher task some time to refresh the cache in the background!
    tokio::time::sleep(Duration::from_millis(1000)).await;

    let endpoint = sd.resolve("ant-matchmaker").await.unwrap();

    assert_eq!(endpoint.address, "127.0.0.1");
    assert_eq!(endpoint.port, 20013);

    sd_writer
        .deregister_local_service("ant-matchmaker")
        .await
        .unwrap();

    // Give the refresher task some time to refresh the cache in the background!
    tokio::time::sleep(Duration::from_millis(1000)).await;

    let endpoint = sd.resolve("ant-matchmaker").await;
    assert!(endpoint.is_none());

    // Initialize a new writer so the previous cache is cleared, too.
    let sd2 = ServiceDiscovery::new(consul.port(), Role::Prod);
    let endpoint = sd2.resolve("ant-matchmaker").await;
    assert!(endpoint.is_none());
}

/// The ServiceMeta Consul holds for a service, read back through the catalog API.
async fn service_meta(consul: &ConsulFixture, service: &str) -> HashMap<String, String> {
    let nodes: Vec<serde_json::Value> = reqwest::get(format!(
        "http://localhost:{}/v1/catalog/service/{service}",
        consul.port()
    ))
    .await
    .unwrap()
    .json()
    .await
    .unwrap();

    assert_eq!(
        nodes.len(),
        1,
        "expected one instance of {service}: {nodes:?}"
    );
    serde_json::from_value(nodes[0]["ServiceMeta"].clone()).unwrap()
}

#[test]
#[traced_test]
async fn register_local_service_sets_role_meta() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_local_service("ant-on-the-web", 20014, Role::Beta, Registration::default())
        .await
        .unwrap();

    assert_eq!(
        service_meta(&consul, "ant-on-the-web").await,
        HashMap::from([
            ("role".to_string(), "beta".to_string()),
            ("scheme".to_string(), "http".to_string()),
        ])
    );
}

#[test]
#[traced_test]
async fn register_local_service_sets_archetype_meta() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_local_service(
            "ant-data-farm",
            20015,
            Role::Prod,
            Registration {
                archetype: Some("postgres"),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(
        service_meta(&consul, "ant-data-farm").await,
        HashMap::from([
            ("role".to_string(), "prod".to_string()),
            ("archetype".to_string(), "postgres".to_string()),
        ])
    );
}

#[test]
#[traced_test]
async fn register_remote_service_sets_role_meta() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_remote_service(
            "ant-measuring-the-database",
            "infra-node",
            "127.0.0.1",
            20016,
            Role::Infra,
        )
        .await
        .unwrap();

    assert_eq!(
        service_meta(&consul, "ant-measuring-the-database").await,
        HashMap::from([("role".to_string(), "infra".to_string())])
    );
}

#[test]
#[traced_test]
async fn list_local_services_skips_services_registered_by_hand() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_local_service("ant-on-the-web", 20017, Role::Prod, Registration::default())
        .await
        .unwrap();
    // Registered on the agent by hand, without the tag.
    reqwest::Client::new()
        .put(format!(
            "http://localhost:{}/v1/agent/service/register",
            consul.port()
        ))
        .json(&serde_json::json!({
            "ID": "registered-by-hand",
            "Name": "registered-by-hand",
            "Address": "localhost",
            "Port": 443,
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    assert_eq!(
        sd_writer.list_local_services().await.unwrap(),
        vec!["ant-on-the-web".to_string()]
    );
}

/// Stopping a service that never registered, or stopping it twice, is fine.
#[test]
#[traced_test]
async fn deregister_local_service_that_is_not_registered_is_ok() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .deregister_local_service("ant-zookeeper")
        .await
        .unwrap();
}

fn node_names(endpoints: &[ant_library::sd::reader::ServiceEndpoint]) -> Vec<String> {
    let mut names: Vec<String> = endpoints.iter().map(|e| e.node.clone()).collect();
    names.sort();
    names
}

/// Beta and prod share one Consul cluster, a lookup only finds its own role.
#[test]
#[traced_test]
async fn service_discovery_finds_only_its_own_role() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());
    sd_writer
        .register_remote_service("ant-data-farm", "prod-node", "10.0.0.1", 7000, Role::Prod)
        .await
        .unwrap();
    sd_writer
        .register_remote_service("ant-data-farm", "beta-node", "10.0.0.2", 7000, Role::Beta)
        .await
        .unwrap();

    let sd = ServiceDiscovery::new(consul.port(), Role::Beta);

    assert_eq!(
        node_names(&sd.resolve_all("ant-data-farm").await),
        vec!["beta-node".to_string()]
    );
}

/// Infrastructure serves every environment.
#[test]
#[traced_test]
async fn service_discovery_finds_infra_services_from_any_role() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());
    sd_writer
        .register_remote_service("ant-monitor", "infra-node", "10.0.0.3", 3242, Role::Infra)
        .await
        .unwrap();

    let sd = ServiceDiscovery::new(consul.port(), Role::Beta);

    assert_eq!(
        node_names(&sd.resolve_all("ant-monitor").await),
        vec!["infra-node".to_string()]
    );
}

/// Prometheus scrapes where the metrics are, which isn't always the port consumers use.
#[test]
#[traced_test]
async fn register_local_service_sets_metrics_meta() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_local_service(
            "ant-on-the-web",
            20018,
            Role::Prod,
            Registration {
                metrics: Some(&MetricsEndpoint {
                    port: 20019,
                    path: None,
                    tls: false,
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    sd_writer
        .register_local_service(
            "ant-matchmaker",
            20020,
            Role::Prod,
            Registration {
                metrics: Some(&MetricsEndpoint {
                    port: 20020,
                    path: Some("/v1/agent/metrics".to_string()),
                    tls: false,
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(
        service_meta(&consul, "ant-on-the-web").await,
        HashMap::from([
            ("role".to_string(), "prod".to_string()),
            ("metrics_port".to_string(), "20019".to_string()),
            ("scheme".to_string(), "http".to_string()),
        ])
    );
    assert_eq!(
        service_meta(&consul, "ant-matchmaker").await,
        HashMap::from([
            ("role".to_string(), "prod".to_string()),
            ("metrics_port".to_string(), "20020".to_string()),
            ("metrics_path".to_string(), "/v1/agent/metrics".to_string()),
            ("scheme".to_string(), "http".to_string()),
        ])
    );
}

/// Prometheus scrapes metrics served over mutual TLS with https, on the service's own port like
/// ant-matchmaker's or on one of their own, and every other metrics port as it is.
#[test]
#[traced_test]
async fn register_local_service_sets_metrics_scheme_for_metrics_over_mtls() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());
    let metrics_on = |port, tls| MetricsEndpoint {
        port,
        path: None,
        tls,
    };

    for (service, port, metrics) in [
        ("ant-matchmaker", 20030, metrics_on(20030, true)),
        ("ant-printing-press", 20031, metrics_on(20032, true)),
        (
            "ant-measuring-the-database",
            20033,
            metrics_on(20033, false),
        ),
    ] {
        sd_writer
            .register_local_service(
                service,
                port,
                Role::Infra,
                Registration {
                    metrics: Some(&metrics),
                    tls: service == "ant-matchmaker",
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }

    for (service, scheme) in [
        ("ant-matchmaker", Some("https")),
        ("ant-printing-press", Some("https")),
        ("ant-measuring-the-database", None),
    ] {
        assert_eq!(
            service_meta(&consul, service)
                .await
                .get("metrics_scheme")
                .map(String::as_str),
            scheme,
            "{service}"
        );
    }
}

/// ant-backing-it-up finds a database's hand through the database's own registration.
#[test]
#[traced_test]
async fn register_local_service_sets_hand_meta() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_local_service(
            "ant-data-farm",
            20021,
            Role::Prod,
            Registration {
                archetype: Some("postgres"),
                hand_port: Some(20022),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(
        service_meta(&consul, "ant-data-farm").await,
        HashMap::from([
            ("role".to_string(), "prod".to_string()),
            ("archetype".to_string(), "postgres".to_string()),
            ("hand_port".to_string(), "20022".to_string()),
            ("hand_scheme".to_string(), "http".to_string()),
        ])
    );
}

#[test]
#[traced_test]
async fn service_discovery_finds_a_databases_hand() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());
    sd_writer
        .register_local_service(
            "ant-data-farm",
            20023,
            Role::Prod,
            Registration {
                archetype: Some("postgres"),
                hand_port: Some(20024),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let sd = ServiceDiscovery::new(consul.port(), Role::Prod);
    let hand = sd.resolve_hand("ant-data-farm").await.unwrap().unwrap();

    assert_eq!(hand.address, "127.0.0.1");
    assert_eq!(hand.port, 20024);
}

#[test]
#[traced_test]
async fn service_discovery_finds_no_hand_for_a_database_without_one() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());
    sd_writer
        .register_local_service(
            "ant-data-farm",
            20025,
            Role::Prod,
            Registration {
                archetype: Some("postgres"),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let sd = ServiceDiscovery::new(consul.port(), Role::Prod);

    assert!(sd.resolve_hand("ant-data-farm").await.unwrap().is_none());
}

#[test]
#[traced_test]
async fn service_discovery_finds_no_hand_in_another_role() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());
    sd_writer
        .register_local_service(
            "ant-data-farm",
            20026,
            Role::Beta,
            Registration {
                archetype: Some("postgres"),
                hand_port: Some(20027),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let sd = ServiceDiscovery::new(consul.port(), Role::Prod);

    assert!(sd.resolve_hand("ant-data-farm").await.unwrap().is_none());
}

/// Every database ant-backing-it-up backs up: postgres services in its role, nothing else.
#[test]
#[traced_test]
async fn service_discovery_lists_its_roles_databases() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());
    for (service, port, role, archetype) in [
        ("ant-data-farm", 20030, Role::Prod, "postgres"),
        ("ant-archive-db", 20031, Role::Prod, "postgres"),
        ("ant-on-the-web", 20032, Role::Prod, "webservice"),
        ("ant-data-silo", 20033, Role::Beta, "postgres"),
    ] {
        sd_writer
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

    let sd = ServiceDiscovery::new(consul.port(), Role::Prod);

    assert_eq!(
        sd.databases().await.unwrap(),
        vec!["ant-archive-db".to_string(), "ant-data-farm".to_string()]
    );
}

/// ant-host-agent's webservices serve plain HTTP: TLS ends at ant-gateway.
#[test]
#[traced_test]
async fn register_local_service_sets_scheme_meta_for_a_webservice() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_local_service(
            "ant-archive-storage",
            20028,
            Role::Prod,
            Registration {
                archetype: Some("webservice"),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(
        service_meta(&consul, "ant-archive-storage").await,
        HashMap::from([
            ("role".to_string(), "prod".to_string()),
            ("archetype".to_string(), "webservice".to_string()),
            ("scheme".to_string(), "http".to_string()),
        ])
    );
}

/// A service with an identity serves mutual TLS, and its callers dial it with TLS by its scheme.
#[test]
#[traced_test]
async fn register_local_service_sets_https_scheme_meta_for_tls() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_local_service(
            "ant-host-agent",
            20034,
            Role::Infra,
            Registration {
                archetype: Some("webservice"),
                tls: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(
        service_meta(&consul, "ant-host-agent").await,
        HashMap::from([
            ("role".to_string(), "infra".to_string()),
            ("archetype".to_string(), "webservice".to_string()),
            ("scheme".to_string(), "https".to_string()),
        ])
    );
}

/// A program like Loki, with no archetype, is dialed by its scheme too: Vector reaches it with TLS
/// once it serves mutual TLS.
#[test]
#[traced_test]
async fn register_local_service_sets_https_scheme_meta_for_tls_without_an_archetype() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_local_service(
            "ant-sawmill",
            20036,
            Role::Prod,
            Registration {
                tls: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(
        service_meta(&consul, "ant-sawmill").await,
        HashMap::from([
            ("role".to_string(), "prod".to_string()),
            ("scheme".to_string(), "https".to_string()),
        ])
    );
}

/// A database serving TLS is reached through Postgres's own negotiation, not by a scheme.
#[test]
#[traced_test]
async fn register_local_service_sets_no_scheme_meta_for_a_database_with_tls() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());

    sd_writer
        .register_local_service(
            "ant-data-farm",
            20035,
            Role::Prod,
            Registration {
                archetype: Some("postgres"),
                tls: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(
        service_meta(&consul, "ant-data-farm").await,
        HashMap::from([
            ("role".to_string(), "prod".to_string()),
            ("archetype".to_string(), "postgres".to_string()),
        ])
    );
}

/// The catalog is every instance registered, healthy or not, like a node outside the fleet whose
/// health nothing checks.
#[test]
#[traced_test]
async fn service_discovery_lists_every_instance_in_the_catalog() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());
    sd_writer
        .register_local_service(
            "ant-archive-storage",
            20029,
            Role::Prod,
            Registration {
                archetype: Some("webservice"),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    // A TTL check starts critical, so the local instance is unhealthy.
    reqwest::Client::new()
        .put(format!(
            "http://localhost:{}/v1/agent/check/register",
            consul.port()
        ))
        .json(&serde_json::json!({
            "Name": "never-passes",
            "ServiceID": "ant-archive-storage",
            "TTL": "10m",
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    sd_writer
        .register_remote_service(
            "ant-archive-storage",
            "remote-node",
            "storage.example.com",
            20030,
            Role::Prod,
        )
        .await
        .unwrap();
    sd_writer
        .register_remote_service(
            "ant-archive-storage",
            "beta-node",
            "beta.example.com",
            20031,
            Role::Beta,
        )
        .await
        .unwrap();

    let sd = ServiceDiscovery::new(consul.port(), Role::Prod);
    let mut instances = sd.resolve_catalog("ant-archive-storage").await.unwrap();
    instances.sort_by_key(|i| i.port);

    assert_eq!(
        instances
            .iter()
            .map(|i| (i.port, i.meta.get("scheme").cloned()))
            .collect::<Vec<_>>(),
        vec![(20029, Some("http".to_string())), (20030, None)]
    );
    assert_eq!(instances[1].node, "remote-node");
    assert_eq!(instances[1].address, "storage.example.com");
    assert!(
        sd.resolve_all("ant-archive-storage")
            .await
            .iter()
            .all(|e| e.port != 20029),
        "the unhealthy instance is only in the catalog"
    );
}

/// Callers spread over a service's instances, with no load balancer between: each lookup picks
/// any one, rather than every caller the first Consul lists.
#[test]
#[traced_test]
async fn service_discovery_resolves_every_instance() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());
    for node in ["node-a", "node-b", "node-c"] {
        sd_writer
            .register_remote_service("ant-archive", node, "10.0.0.4", 3255, Role::Prod)
            .await
            .unwrap();
    }

    let sd = ServiceDiscovery::new(consul.port(), Role::Prod);
    let mut resolved = vec![];
    // Each instance is missed by all 100 with a chance of (2/3)^100, about 2e-18.
    for _ in 0..100 {
        resolved.push(sd.resolve("ant-archive").await.unwrap());
    }
    let mut nodes = node_names(&resolved);
    nodes.dedup();

    assert_eq!(nodes, vec!["node-a", "node-b", "node-c"]);
}

/// An instance at one of this host's own addresses is called without crossing the network, and
/// isn't lost with another host. A local registration is at 127.0.0.1, this host's.
#[test]
#[traced_test]
async fn service_discovery_resolves_only_the_instance_on_its_own_host() {
    let consul = ConsulFixture::new().await;
    let sd_writer = ServiceDiscoveryWriter::new(consul.port());
    sd_writer
        .register_local_service("ant-archive", 3255, Role::Prod, Registration::default())
        .await
        .unwrap();
    for (node, address) in [("node-a", "10.0.0.5"), ("node-b", "10.0.0.6")] {
        sd_writer
            .register_remote_service("ant-archive", node, address, 3255, Role::Prod)
            .await
            .unwrap();
    }

    let sd = ServiceDiscovery::new(consul.port(), Role::Prod);
    let mut addresses = vec![];
    for _ in 0..100 {
        addresses.push(sd.resolve("ant-archive").await.unwrap().address);
    }
    addresses.dedup();

    assert_eq!(addresses, vec!["127.0.0.1"]);
}
