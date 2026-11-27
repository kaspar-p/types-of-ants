use std::{collections::HashMap, path::PathBuf, sync::Arc};

use ant_host_agent::{
    client::{AntHostAgentClient, AntHostAgentClientConfig, AntHostAgentClientFactory},
    state::AntHostAgentState,
};
use ant_library::{
    db::TypesOfAntsDatabase, sd::writer::ServiceDiscoveryWriter, services::Services,
};
use ant_library_test::{
    axum_test_client::TestClient, consul_fixture::ConsulFixture, db::TestDatabase,
};
use ant_zookeeper::{
    dns::{Dns, TxtRecord},
    make_routes,
    state::AntZookeeperState,
};
use ant_zookeeper_db::AntZooStorageClient;
use async_trait::async_trait;
use chrono::Utc;
use flate2::{write::GzEncoder, Compression};
use rsa::rand_core::OsRng;
use tempfile::NamedTempFile;
use tokio::{
    fs::{create_dir_all, File},
    io::AsyncWriteExt,
    net::TcpListener,
    sync::Mutex,
    task::JoinHandle,
};

/// Enabling a service writes to /etc/systemd/system and talks to systemd over D-Bus, which a test
/// process can't do. Every other ant-host-agent route runs for real.
async fn fake_systemd_enable(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if req.method() == http::Method::POST && req.uri().path() == "/service/service" {
        return axum::response::IntoResponse::into_response((
            http::StatusCode::OK,
            "Service enabled.",
        ));
    }

    next.run(req).await
}

struct TestDns {
    records: Mutex<HashMap<String, Vec<TxtRecord>>>,
}

impl TestDns {
    pub fn new() -> Self {
        TestDns {
            records: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl Dns for TestDns {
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
            .or_insert_with(|| vec![])
            .push(record.clone());

        Ok(record)
    }

    async fn delete_txt_record(&self, record_id: &str) -> Result<(), anyhow::Error> {
        for (_, v) in self.records.lock().await.iter_mut() {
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

    _guard: TestDatabase,
    _consul: ConsulFixture,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // let _ = std::fs::remove_dir_all(&self.state.root_dir);
    }
}

#[derive(Clone)]
struct TestAntHostAgentService {
    _ant_host_agent_handle: Arc<JoinHandle<()>>,

    cfg: AntHostAgentClientConfig,
}

impl TestAntHostAgentService {
    pub async fn new(ant_host_agent_service: axum::Router) -> Result<Self, anyhow::Error> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("Could not bind ephemeral socket");
        let addr = listener.local_addr().unwrap();

        let handle = tokio::spawn(async move {
            let server = axum::serve(listener, ant_host_agent_service);
            server.await.expect("server error");
        });

        let cfg = AntHostAgentClientConfig {
            endpoint: addr.ip().to_string(),
            port: addr.port(),
        };

        Ok(Self {
            _ant_host_agent_handle: Arc::new(handle),
            cfg,
        })
    }
}

impl AntHostAgentClientFactory for TestAntHostAgentService {
    fn new_client(&self, _cfg: AntHostAgentClientConfig) -> AntHostAgentClient {
        AntHostAgentClient::new(self.cfg.clone())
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

        let consul = ConsulFixture::new().await;

        let ant_host_agent_state = AntHostAgentState {
            sd: Arc::new(ServiceDiscoveryWriter::new(consul.port())),
            archive_root_dir: root_dir.join("hostagent-archive"),
            install_root_dir: root_dir.join("hostagent-install"),
            credstore_dir: root_dir.join("hostagent-credstore"),
        };
        create_dir_all(&ant_host_agent_state.archive_root_dir)
            .await
            .unwrap();
        create_dir_all(&ant_host_agent_state.install_root_dir)
            .await
            .unwrap();

        let ant_host_agent_service = ant_host_agent::make_routes(ant_host_agent_state.clone())
            .unwrap()
            .layer(axum::middleware::from_fn(fake_systemd_enable));

        {
            create_dir_all(root_dir.join("envs")).await.unwrap();

            {
                let mut ant_host_agent_env =
                    File::create(root_dir.join("envs").join("ant-host-agent.beta.build.cfg"))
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
                    .write_all("PORT=3232\n".as_bytes())
                    .await
                    .unwrap();
            }
            // services.json places ant-gateway in prod, and pipelines also have a beta stage.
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
                        format!(
                            "ANT_GATEWAY_FLAGS_FROM_ENV=\"--flag=val1 --flag2=\\\"val2\\\"\"\n",
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();

                inject_closure_handlebars_replacement(&mut ant_gateway_env).await;
            }
            {
                let mut beta_env = File::create(root_dir.join("envs").join("beta.build.cfg"))
                    .await
                    .unwrap();
                beta_env
                    .write_all("TYPESOFANTS_ENV=beta\n".as_bytes())
                    .await
                    .unwrap();

                inject_closure_handlebars_replacement(&mut beta_env).await;
            }
        }

        let services = Services::from_path(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join("integration")
                .join("services.json"),
        )
        .expect("bad test services.json");

        let db = AntZooStorageClient::connect(&_guard.config).await.unwrap();
        let engine = Arc::new(
            ant_zookeeper::pipeline_engine::engine::PipelineEngine::new(db.pool())
                .await
                .unwrap(),
        );

        let state = AntZookeeperState {
            dns: Arc::new(Mutex::new(TestDns::new())),
            rng: OsRng,
            services: Arc::new(services),
            acme_url: acme_lib::DirectoryUrl::LetsEncryptStaging,
            acme_contact_email: "integ-test@typesofants.org".to_string(),
            root_dir: root_dir,
            db,
            engine,
            ant_host_agent_factory: Arc::new(Mutex::new(
                TestAntHostAgentService::new(ant_host_agent_service)
                    .await
                    .unwrap(),
            )),
        };

        let routes = make_routes(state.clone()).unwrap();

        let client = TestClient::new(routes).await;

        Fixture {
            client,
            state,
            ant_host_agent_state,
            _consul: consul,
            _guard,
        }
    }

    /// Create a tarfile from a test directory in the "archives/" directory
    pub fn make_tarfile_fixture(&self, tar_dir_name: &str) -> NamedTempFile {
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

            tarfile.finish().unwrap();
        }

        dst
    }
}
