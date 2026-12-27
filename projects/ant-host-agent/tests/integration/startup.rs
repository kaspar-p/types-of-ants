use std::fs;

use ant_host_agent::systemd::scan::register_agent;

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
