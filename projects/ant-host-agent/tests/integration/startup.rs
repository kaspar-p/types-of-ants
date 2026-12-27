use std::fs;

use ant_host_agent::{routes::service::own_identity, systemd::scan::register_agent};

use crate::fixture::TestFixture;

/// The agent restarting onto a version with `tls` starts before its own unit is active, so the scan
/// of active units can't be what registers it: Consul would keep the version before's scheme, and
/// every caller would reach a TLS agent in plaintext.
#[tokio::test]
async fn startup_registers_the_agent_with_its_tls_scheme() {
    let fixture = TestFixture::new("startup_registers_the_agent_with_its_tls_scheme").await;
    let current = fixture
        .install_root_dir
        .join("ant-host-agent")
        .join("current");
    fs::create_dir_all(&current).unwrap();
    fs::write(
        current.join("anthill.json"),
        r#"{
            "project": "ant-host-agent",
            "build": "makefile",
            "cluster": "global_infrastructure",
            "archetype": "webservice",
            "tls": { "callers": ["service.ant-zookeeper"] },
            "ports": { "primary": 3232, "metrics": 3263 }
        }"#,
    )
    .unwrap();

    register_agent(&fixture.state).await.unwrap();

    let registration: serde_json::Value = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(format!(
            "http://localhost:{}/v1/agent/service/ant-host-agent",
            fixture.consul.port()
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(registration["Meta"]["scheme"], "https");
    assert_eq!(registration["Meta"]["role"], "infra");
}

/// A host's first agent, installed by hand beside ant-notary-agent, has no identity unit yet: it
/// writes its own, like a deploy writes every service's, and serves once spiffe-helper wrote its
/// certificate.
#[tokio::test]
async fn startup_runs_the_agents_identity_unit_and_waits_for_its_certificate() {
    let fixture =
        TestFixture::new("startup_runs_the_agents_identity_unit_and_waits_for_its_certificate")
            .await;
    let tls_dir = fixture.credstore_dir.join("ant-host-agent").join("tls");
    let writer = {
        let tls_dir = tls_dir.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            fs::create_dir_all(&tls_dir).unwrap();
            for file in ["cert.pem", "key.pem", "roots.pem"] {
                fs::write(tls_dir.join(file), "PEM").unwrap();
            }
        })
    };

    let files = own_identity(&fixture.state).await.unwrap();

    writer.await.unwrap();
    assert_eq!(files.dir(), tls_dir);
    assert_eq!(
        fixture
            .systemd
            .unit("ant-host-agent-identity.service")
            .map(|u| u.active),
        Some("active".to_string())
    );
    let unit =
        fs::read_to_string(fixture.unit_dir.join("ant-host-agent-identity.service")).unwrap();
    assert!(
        unit.contains("ant-notary-agent/current/spiffe-helper -config "),
        "{unit}"
    );
}
