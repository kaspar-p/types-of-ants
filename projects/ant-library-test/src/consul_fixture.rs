use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use ant_library::identity;

use tempfile::TempDir;
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

use ant_library_process::prefix_log;

use crate::tls_fixture::Ca;

pub struct ConsulFixture {
    _consul: tokio::process::Child,
    _data_dir: TempDir,
    handles: Vec<JoinHandle<()>>,
    consul_port: u16,
    https_port: Option<u16>,
    _identity: Option<TempDir>,
}

fn unused_port() -> u16 {
    portpicker::pick_unused_port().expect("No ports free: http")
}

impl Drop for ConsulFixture {
    fn drop(&mut self) {
        // The agent itself stops as `_consul` drops: it's spawned kill_on_drop.
        info!("Dropping read handles");
        for handle in &self.handles {
            handle.abort();
        }
    }
}

impl ConsulFixture {
    pub async fn new() -> Self {
        Self::start(unused_port(), None).await
    }

    /// An agent that also serves its API over mutual TLS, as ant-matchmaker does with its
    /// certificate: as `service.ant-matchmaker.infra` from `ca`, to callers with a certificate from
    /// `ca`, on `https_port`.
    pub async fn with_tls(ca: &Ca) -> Self {
        let name = identity::service_name("ant-matchmaker", "infra");
        Self::start(unused_port(), Some(ca.issue(&name))).await
    }

    /// An agent on `http_port`, or on another when that's taken.
    async fn start(http_port: u16, identity: Option<TempDir>) -> Self {
        // Verify the consul binary is present before trying to start the agent,
        // so the error is actionable rather than a bare NotFound from spawn().
        match std::process::Command::new("consul")
            .arg("version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                panic!(
                    "consul binary not found in PATH — install it to run tests that use ConsulFixture: https://developer.hashicorp.com/consul/install"
                );
            }
            Err(e) => panic!(
                "consul binary check failed: {}",
                ant_library::errors::chain(&e)
            ),
            Ok(_) => {}
        }

        // A port picked as unused can be taken by another test's agent before this one binds it:
        // then this agent exits, and is started again on other ports.
        const MAX_STARTS: usize = 5;
        let mut http_port = http_port;
        for _ in 0..MAX_STARTS {
            let tls = identity.as_ref().map(|dir| dir.path());
            if let Some(mut fixture) = Self::launch(http_port, tls).await {
                fixture._identity = identity;
                return fixture;
            }
            http_port = unused_port();
        }
        panic!("Consul didn't start in {MAX_STARTS} tries, each lost its ports to other agents.")
    }

    /// An agent on `http_port`, and with the identity in `tls` on an https port, none if it
    /// couldn't have its ports.
    async fn launch(http_port: u16, tls: Option<&Path>) -> Option<Self> {
        let gossip_port = portpicker::pick_unused_port().expect("No ports free: gossip");
        let server_port = portpicker::pick_unused_port().expect("No ports free: server");
        let https_port = tls.map(|_| portpicker::pick_unused_port().expect("No ports free: https"));

        let data_dir = tempfile::tempdir().unwrap();
        // Tests share the node name, the ID tells this agent from another test's on the same port.
        let node_id = uuid::Uuid::new_v4().to_string();

        info!("Binding Consul to port {http_port}");

        let mut cmd = tokio::process::Command::new("consul");
        let cmd = cmd
            .arg("agent")
            .arg("-server")
            .args(["-node", "test-node1"])
            .args(["-node-id", node_id.as_str()])
            .args([
                "-config-file",
                PathBuf::from(env!("CARGO_WORKSPACE_DIR"))
                    .join("projects")
                    .join("ant-library-test")
                    .join("test-data")
                    .join("consul.hcl")
                    .to_str()
                    .unwrap(),
            ])
            .args(["-http-port", http_port.to_string().as_str()])
            .args(["-serf-lan-port", gossip_port.to_string().as_str()])
            .args(["-server-port", server_port.to_string().as_str()])
            .args(["-bootstrap-expect", "1"])
            .args(["-data-dir", data_dir.path().as_os_str().to_str().unwrap()])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        if let (Some(dir), Some(port)) = (tls, https_port) {
            let file = |name: &str| dir.join(name).display().to_string();
            cmd.args([
                "-hcl",
                &format!(
                    r#"ports {{ https = {port} }}
                    tls {{
                      https {{
                        ca_file = "{}"
                        cert_file = "{}"
                        key_file = "{}"
                        verify_incoming = true
                      }}
                    }}"#,
                    file(identity::ROOTS_FILE),
                    file(identity::CERTIFICATE_FILE),
                    file(identity::KEY_FILE),
                ),
            ]);
        }

        let mut consul = cmd.spawn().unwrap();

        let handles = prefix_log("consul", &mut consul).expect("failed to tail consul logs");
        let give_up = |handles: Vec<JoinHandle<()>>| {
            for handle in handles {
                handle.abort();
            }
            None
        };

        const MAX_ATTEMPTS: i32 = 250;
        for _ in 0..MAX_ATTEMPTS {
            if let Ok(Some(status)) = consul.try_wait() {
                warn!("Consul exited ({status}), its ports were taken");
                return give_up(handles);
            }
            match Self::agent_node_id(http_port).await {
                Some(id) if id == node_id => {
                    info!("Consul started...");
                    return Some(Self {
                        _consul: consul,
                        _data_dir: data_dir,
                        handles,
                        consul_port: http_port,
                        https_port,
                        _identity: None,
                    });
                }
                Some(id) => {
                    warn!("Port {http_port} is another test's Consul ({id})");
                    return give_up(handles);
                }
                None => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }

        panic!("Timed out waiting for consul's healthcheck after {MAX_ATTEMPTS} attempts.")
    }

    /// The node ID of the agent answering on `port`, none if none answers yet.
    async fn agent_node_id(port: u16) -> Option<String> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .expect("failed to build health-check client");

        let agent: serde_json::Value = match client
            .get(format!("http://localhost:{}/v1/agent/self", port))
            .send()
            .await
            .and_then(|r| r.error_for_status())
        {
            Ok(res) => res.json().await.ok()?,
            Err(e) => {
                error!(
                    "ANT-ERR-046: Failed to get Consul's health: {}",
                    ant_library::errors::chain(&e)
                );
                return None;
            }
        };
        agent["Config"]["NodeID"].as_str().map(str::to_string)
    }

    pub fn port(&self) -> u16 {
        self.consul_port
    }

    /// Where the API is served over mutual TLS, for an agent started `with_tls`.
    pub fn https_port(&self) -> u16 {
        self.https_port.expect("an agent started with_tls")
    }
}

#[cfg(test)]
mod test {
    use super::ConsulFixture;

    /// Tests run in parallel and pick ports at random, so two fixtures can be given the same
    /// port: the second's agent fails to bind it, and must not take the first's agent for its own,
    /// which goes away with the first's test.
    #[tokio::test]
    async fn consul_fixture_runs_its_own_agent_when_its_port_is_taken() {
        let first = ConsulFixture::new().await;

        let second = ConsulFixture::start(first.port(), None).await;

        assert_ne!(second.port(), first.port());
    }
}
