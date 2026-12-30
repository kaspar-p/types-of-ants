use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

use ant_gateway_config::{
    client::{AntGatewayConfigClient, AntGatewayConfigClientFactory},
    nginx::Nginx,
    render::RenderConfig,
    state::AntGatewayConfigState,
};
use ant_host_agent::{
    client::{AntHostAgentClient, AntHostAgentClientConfig, AntHostAgentClientFactory, ClientTls},
    state::AntHostAgentState,
    systemd::memory::MemorySystemd,
};
use ant_library::{
    db::TypesOfAntsDatabase,
    sd::{writer::ServiceDiscoveryWriter, Role},
    serve::serve_mtls,
    services::{host_address, Services},
    tls::{Callers, Files, Mtls},
};
use ant_library_test::{
    axum_test_client::TestClient, consul_fixture::ConsulFixture, db::TestDatabase, tls_fixture::Ca,
};
use ant_zookeeper::{
    consul::Consul,
    dns::{Dns, DnsRecord, RecordContent, TxtRecord},
    make_routes,
    notary::Registrar,
    secrets::{memory::store_with_identity, SecretId},
    services::ServicesFile,
    state::AntZookeeperState,
};
use ant_zookeeper_db::AntZooStorageClient;
use async_trait::async_trait;
use chrono::Utc;
use flate2::{write::GzEncoder, Compression};
use tempfile::NamedTempFile;
use tokio::{
    fs::{create_dir_all, File},
    io::AsyncWriteExt,
    net::TcpListener,
    sync::Mutex,
    task::JoinHandle,
};

struct TestDns {
    records: Mutex<HashMap<String, Vec<TxtRecord>>>,
    /// The zone's other records, kept apart from the TXT challenge records above.
    zone: Mutex<Vec<DnsRecord>>,
    next_id: std::sync::atomic::AtomicU64,
}

impl TestDns {
    pub fn new() -> Self {
        TestDns {
            records: Mutex::new(HashMap::new()),
            zone: Mutex::new(vec![]),
            next_id: std::sync::atomic::AtomicU64::new(0),
        }
    }
}

#[async_trait]
impl Dns for TestDns {
    async fn list_records(&self) -> Result<Vec<DnsRecord>, anyhow::Error> {
        Ok(self.zone.lock().await.clone())
    }

    async fn create_record(
        &self,
        name: &str,
        content: RecordContent,
        proxied: bool,
    ) -> Result<(), anyhow::Error> {
        let id = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            .to_string();
        self.zone.lock().await.push(DnsRecord {
            id,
            name: name.to_string(),
            content,
            proxied,
        });
        Ok(())
    }

    async fn update_record(
        &self,
        id: &str,
        name: &str,
        content: RecordContent,
        proxied: bool,
    ) -> Result<(), anyhow::Error> {
        let mut zone = self.zone.lock().await;
        let record = zone
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| anyhow::anyhow!("no record {id}"))?;
        record.name = name.to_string();
        record.content = content;
        record.proxied = proxied;
        Ok(())
    }

    async fn delete_record(&self, id: &str) -> Result<(), anyhow::Error> {
        self.zone.lock().await.retain(|r| r.id != id);
        Ok(())
    }

    async fn put_txt_record(
        &self,
        domain: &str,
        val: String,
    ) -> Result<ant_zookeeper::dns::TxtRecord, anyhow::Error> {
        if let Some(record) = self
            .list_txt_records(domain)
            .await?
            .iter()
            .find(|record| record.content == val)
        {
            return Ok(record.clone());
        }

        let record = TxtRecord {
            id: Utc::now().to_rfc3339(),
            content: val,
        };
        let mut domain_records = self.records.lock().await;

        domain_records
            .entry(domain.to_string())
            .or_insert_with(std::vec::Vec::new)
            .push(record.clone());

        Ok(record)
    }

    async fn delete_txt_record(&self, record_id: &str) -> Result<(), anyhow::Error> {
        for v in self.records.lock().await.values_mut() {
            v.iter_mut()
                .position(|record| record.id == record_id)
                .map(|idx| v.remove(idx));
        }

        Ok(())
    }

    async fn list_txt_records(&self, domain: &str) -> Result<Vec<TxtRecord>, anyhow::Error> {
        Ok(self
            .records
            .lock()
            .await
            .get(domain)
            .unwrap_or(&vec![])
            .clone())
    }
}

pub struct Fixture {
    pub client: TestClient,
    pub state: AntZookeeperState,
    pub ant_host_agent_state: AntHostAgentState,
    /// The ant-gateway-config every host's client reaches, nginx stubbed out.
    pub ant_gateway_config_state: AntGatewayConfigState,
    /// The test's own copy of tests/integration/services.json, which it can edit while running.
    pub services_path: PathBuf,
    /// The entries replication wrote to ant-notary.
    pub registrar: Arc<RecordingRegistrar>,
    /// The root ant-zookeeper's identity is issued under, which also issues a test database's.
    pub ca: Arc<Ca>,

    _guard: TestDatabase,
    _consul: ConsulFixture,
}

/// ant-notary's entries, as replication writes them: (host, name, service_id), each once. With
/// `down`, ant-notary can't be reached.
#[derive(Default)]
pub struct RecordingRegistrar {
    pub entries: std::sync::Mutex<Vec<(String, String, String)>>,
    pub down: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl Registrar for RecordingRegistrar {
    async fn ensure_entry(
        &self,
        host: &str,
        name: &str,
        service_id: &str,
    ) -> Result<bool, anyhow::Error> {
        if self.down.load(std::sync::atomic::Ordering::SeqCst) {
            anyhow::bail!("ant-notary is down");
        }
        let entry = (host.to_string(), name.to_string(), service_id.to_string());
        let mut entries = self.entries.lock().unwrap();
        if entries.contains(&entry) {
            return Ok(false);
        }
        entries.push(entry);
        Ok(true)
    }
}

/// Accepts every config: what nginx makes of it is ant-gateway-config's own tests' business.
struct AcceptingNginx;

#[async_trait]
impl Nginx for AcceptingNginx {
    async fn test(&self) -> Result<(), anyhow::Error> {
        Ok(())
    }

    async fn reload(&self) -> Result<(), anyhow::Error> {
        Ok(())
    }
}

/// Every host's ant-gateway-config is the one local server, answering only at the hosts' full
/// names, as DNS does off the LAN. A bare host ID resolves only on the LAN, so a client asked for
/// one gets a port nothing listens on. It serves mutual TLS to the callers its anthill.json names,
/// as it does on a host, with a certificate from the test CA.
struct TestAntGatewayConfigService {
    port: u16,
    addresses: HashSet<String>,
    unreachable: u16,
    /// ant-zookeeper's identity, which the clients present.
    identity: Files,
    _certificate: tempfile::TempDir,
    _handle: JoinHandle<()>,
}

impl TestAntGatewayConfigService {
    async fn new(
        state: AntGatewayConfigState,
        services: &Services,
        ca: &Ca,
        identity: Files,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let certificate = ca.issue(&ant_library::identity::service_name(
            "ant-gateway-config",
            Role::Infra.as_str(),
        ));
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ant-gateway-config");
        let mtls = ant_library::tls::serving_in(&project, Some(Files::new(certificate.path())))
            .unwrap()
            .expect("ant-gateway-config serves mutual TLS");
        let app = ant_gateway_config::make_routes(state);
        let handle = tokio::spawn(async move {
            serve_mtls(listener, app, mtls).await.expect("server error");
        });

        let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let unreachable = closed.local_addr().unwrap().port();
        drop(closed);

        Self {
            port,
            addresses: services
                .hosts()
                .map(|(host, _)| host_address(host))
                .collect(),
            unreachable,
            identity,
            _certificate: certificate,
            _handle: handle,
        }
    }
}

impl AntGatewayConfigClientFactory for TestAntGatewayConfigService {
    fn new_client(&self, address: &str) -> Result<AntGatewayConfigClient, anyhow::Error> {
        let port = if self.addresses.contains(address) {
            self.port
        } else {
            self.unreachable
        };
        AntGatewayConfigClient::new(&self.identity, "127.0.0.1", port)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // let _ = std::fs::remove_dir_all(&self.state.root_dir);
    }
}

/// Every host's ant-host-agent, answering only at the hosts' full names, as DNS does off the LAN.
/// A bare host ID resolves only on the LAN, so a client asked for one gets a port nothing listens
/// on. It serves only mutual TLS, as an agent does, with certificates from a test CA: one agent
/// for every host, so the one name its certificate carries.
#[derive(Clone)]
struct TestAntHostAgentService {
    _ant_host_agent_handle: Arc<JoinHandle<()>>,
    /// The agent's and ant-zookeeper's certificates, kept until the fixture drops.
    _certificates: Arc<(tempfile::TempDir, tempfile::TempDir)>,

    cfg: AntHostAgentClientConfig,
    addresses: HashSet<String>,
    unreachable: AntHostAgentClientConfig,
}

/// The name the test agent's certificate carries.
const TEST_AGENT_NAME: &str = "machine.test-agent";

impl TestAntHostAgentService {
    pub async fn new(
        ant_host_agent_service: axum::Router,
        services: &Services,
        ca: &Ca,
    ) -> Result<Self, anyhow::Error> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("Could not bind ephemeral socket");
        let addr = listener.local_addr().unwrap();

        let agent = ca.issue(TEST_AGENT_NAME);
        let zookeeper = ca.issue("service.ant-zookeeper.infra");
        let mtls = Mtls::new(
            "ant-host-agent",
            Files::new(agent.path()),
            Callers::new(vec!["service.ant-zookeeper".to_string()], "infra"),
        );
        let handle = tokio::spawn(async move {
            serve_mtls(listener, ant_host_agent_service, mtls)
                .await
                .expect("server error");
        });

        let tls = ClientTls {
            files: Files::new(zookeeper.path()),
            server_name: TEST_AGENT_NAME.to_string(),
        };
        let cfg = AntHostAgentClientConfig {
            endpoint: addr.ip().to_string(),
            port: addr.port(),
            tls: tls.clone(),
        };

        let closed = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("Could not bind ephemeral socket");
        let unreachable = AntHostAgentClientConfig {
            endpoint: "127.0.0.1".to_string(),
            port: closed.local_addr().unwrap().port(),
            tls,
        };
        drop(closed);

        Ok(Self {
            _ant_host_agent_handle: Arc::new(handle),
            _certificates: Arc::new((agent, zookeeper)),
            cfg,
            addresses: services
                .hosts()
                .map(|(host, _)| host_address(host))
                .collect(),
            unreachable,
        })
    }
}

impl TestAntHostAgentService {
    /// ant-zookeeper's identity, which the agent admits.
    fn identity(&self) -> Files {
        self.cfg.tls.files.clone()
    }
}

impl AntHostAgentClientFactory for TestAntHostAgentService {
    fn new_client(
        &self,
        cfg: AntHostAgentClientConfig,
    ) -> Result<AntHostAgentClient, anyhow::Error> {
        if self.addresses.contains(&cfg.endpoint) {
            AntHostAgentClient::new(self.cfg.clone())
        } else {
            AntHostAgentClient::new(self.unreachable.clone())
        }
    }
}

async fn inject_closure_handlebars_replacement(env_file: &mut File) {
    // When calling function_name!() in a test to get a unique directory, the async-test
    // wrapper makes a closure, so the name is something silly like:
    //  "integration::service::service_artifact_docker_compose_includes_variables::{{closure}}"
    // which Handlebars, when placing INSTALL_DIR and PERSIST_DIR variables into the systemd template file, sees as a bad substitution!
    //
    // We resolve this just by providing it, even though it's silly...
    env_file
        .write_all("closure=\"{{closure}}\"\n".as_bytes())
        .await
        .unwrap();
}

impl Fixture {
    pub async fn new(function_name: &str) -> Self {
        let _guard = TestDatabase::new("ant-zookeeper-db").await;

        let root_dir = PathBuf::from(dotenv::var("CARGO_MANIFEST_DIR").unwrap())
            .join("tests")
            .join("integration")
            .join("test-fs")
            .join(function_name);
        // Start from nothing: leftovers from an earlier run, like an installed v1.1, would make
        // this run install v1.2 and assert against stale files.
        let _ = tokio::fs::remove_dir_all(&root_dir).await;
        create_dir_all(&root_dir).await.unwrap();
        // As main does on startup.
        ant_zookeeper::fs::clear_scratch(&root_dir).unwrap();

        // The root ant-zookeeper's identity is issued under, which the Consul agent trusts.
        let ca = Arc::new(Ca::new("test root"));
        let consul = ConsulFixture::with_tls(&ca).await;

        let ant_host_agent_state = AntHostAgentState {
            sd: Arc::new(ServiceDiscoveryWriter::new(consul.port())),
            systemd: Arc::new(MemorySystemd::new(root_dir.join("hostagent-install"))),
            archive_root_dir: root_dir.join("hostagent-archive"),
            install_root_dir: root_dir.join("hostagent-install"),
            credstore_dir: root_dir.join("hostagent-credstore"),
            unit_dir: root_dir.join("hostagent-systemd"),
            identity_wait: std::time::Duration::from_millis(300),
        };
        create_dir_all(&ant_host_agent_state.archive_root_dir)
            .await
            .unwrap();
        create_dir_all(&ant_host_agent_state.install_root_dir)
            .await
            .unwrap();
        create_dir_all(&ant_host_agent_state.unit_dir)
            .await
            .unwrap();

        let ant_host_agent_service =
            ant_host_agent::make_routes(ant_host_agent_state.clone()).unwrap();

        {
            create_dir_all(root_dir.join("envs")).await.unwrap();

            for environment in ["beta", "prod"] {
                let mut ant_host_agent_env = File::create(
                    root_dir
                        .join("envs")
                        .join(format!("ant-host-agent.{environment}.build.cfg")),
                )
                .await
                .unwrap();
                ant_host_agent_env
                .write_all(
                    format!(
                        "ANT_FS_HOST_PORTS={}\n",
                        serde_json::json!([{ "url": "antworker002.hosts.typesofants.org:3237", "tls": false }])
                    .to_string().replace("\"", "\\\""))
                    .as_bytes(),
                )
                .await
                .unwrap();

                ant_host_agent_env
                    .write_all("PRIMARY_PORT=3232\n".as_bytes())
                    .await
                    .unwrap();
            }
            for environment in ["beta", "prod"] {
                let mut ant_gateway_env = File::create(
                    root_dir
                        .join("envs")
                        .join(format!("ant-gateway.{environment}.build.cfg")),
                )
                .await
                .unwrap();

                ant_gateway_env
                    .write_all("ANT_GATEWAY_FQDN=\"test.typesofants.org\"\n".as_bytes())
                    .await
                    .unwrap();

                let d = serde_json::json!({
                    "some": "data"
                });
                let d = serde_json::Value::String(serde_json::to_string(&d).unwrap());
                ant_gateway_env
                    .write_all(
                        format!(
                            "ANT_GATEWAY_JSON_DATA={}\n",
                            serde_json::to_string(&d).unwrap()
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();

                ant_gateway_env
                    .write_all(
                        "ANT_GATEWAY_FLAGS_FROM_ENV=\"--flag=val1 --flag2=\\\"val2\\\"\"\n"
                            .to_string()
                            .as_bytes(),
                    )
                    .await
                    .unwrap();

                inject_closure_handlebars_replacement(&mut ant_gateway_env).await;
            }
            for environment in ["beta", "prod"] {
                let mut global_env = File::create(
                    root_dir
                        .join("envs")
                        .join(format!("{environment}.build.cfg")),
                )
                .await
                .unwrap();
                global_env
                    .write_all(format!("TYPESOFANTS_ENV={environment}\n").as_bytes())
                    .await
                    .unwrap();

                inject_closure_handlebars_replacement(&mut global_env).await;
            }
        }

        let services_path = root_dir.join("services.json");
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join("integration")
                .join("services.json"),
            &services_path,
        )
        .unwrap();
        let services = Services::from_path(&services_path).expect("bad test services.json");
        let ant_host_agent_factory =
            TestAntHostAgentService::new(ant_host_agent_service, &services, &ca)
                .await
                .unwrap();
        let identity = ant_host_agent_factory.identity();

        let db = AntZooStorageClient::connect(&_guard.config).await.unwrap();
        let engine = Arc::new(
            ant_zookeeper::pipeline_engine::engine::PipelineEngine::new(db.pool())
                .await
                .unwrap(),
        );

        let ant_gateway_config_state = AntGatewayConfigState::new(
            root_dir.join("gateway-config").join("routes.json"),
            root_dir
                .join("gateway-config")
                .join("routes.d")
                .join("routes.conf"),
            RenderConfig {
                certificate: "/run/secrets/tls_cert".to_string(),
                certificate_key: "/run/secrets/tls_key".to_string(),
                lan_cidrs: vec!["192.168.1.0/24".to_string()],
                cache_dir: "/var/cache/nginx/ant-routes".to_string(),
                identity_dir: "/run/typesofants/tls".to_string(),
            },
            Arc::new(AcceptingNginx),
        )
        .unwrap();

        let ant_gateway_config_factory = TestAntGatewayConfigService::new(
            ant_gateway_config_state.clone(),
            &services,
            &ca,
            identity.clone(),
        )
        .await;

        let registrar = Arc::new(RecordingRegistrar::default());
        let state = AntZookeeperState {
            secrets: store_with_identity(&root_dir),
            dns: Arc::new(Mutex::new(TestDns::new())),
            rng: Arc::new(ant_library::rng::SystemRng),
            services: ServicesFile::new(services_path.clone()),
            acme_url: instant_acme::LetsEncrypt::Staging.url().to_string(),
            acme_contact_email: "integ-test@typesofants.org".to_string(),
            root_dir,
            db,
            engine,
            ant_host_agent_factory: Arc::new(Mutex::new(ant_host_agent_factory)),
            ant_gateway_config_factory: Arc::new(ant_gateway_config_factory),
            consul: Arc::new(Consul::new(
                vec!["127.0.0.1".to_string()],
                consul.https_port(),
                identity.clone(),
            )),
            identity,
            registrar: registrar.clone(),
        };

        let routes = make_routes(state.clone()).unwrap();

        let client = TestClient::new(routes).await;

        Fixture {
            client,
            state,
            ant_host_agent_state,
            ant_gateway_config_state,
            services_path,
            registrar,
            ca,
            _consul: consul,
            _guard,
        }
    }

    /// Write `name` to secrets-db in `environment`, encrypted, as `ah tool secret create` does.
    pub fn secret(&self, environment: &str, name: &str, value: &[u8]) {
        self.state
            .secrets
            .write(SecretId::new(environment, name, None), value)
            .unwrap();
    }

    /// Create a tarfile from a test directory in the "archives/" directory, with the VERSION file
    /// `anthill build` writes into every artifact.
    pub fn make_tarfile_fixture(&self, tar_dir_name: &str, version: &str) -> NamedTempFile {
        let dst = NamedTempFile::new().unwrap();

        let enc_dst = GzEncoder::new(&dst, Compression::fast());

        {
            let mut tarfile = tar::Builder::new(enc_dst);

            tarfile
                .append_dir_all(
                    ".",
                    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("tests")
                        .join("integration")
                        .join("test-archives")
                        .join(tar_dir_name),
                )
                .unwrap();

            let mut header = tar::Header::new_gnu();
            header.set_size(version.len() as u64);
            header.set_mode(0o644);
            tarfile
                .append_data(&mut header, "VERSION", version.as_bytes())
                .unwrap();

            tarfile.finish().unwrap();
        }

        dst
    }
}
