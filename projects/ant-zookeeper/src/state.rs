use std::{path::PathBuf, sync::Arc};

use ant_gateway_config::client::AntGatewayConfigClientFactory;
use ant_host_agent::client::AntHostAgentClientFactory;
use ant_library::{rng::Rng, tls::Files};
use ant_zookeeper_db::AntZooStorageClient;
use tokio::sync::Mutex;

use crate::consul::Consul;
use crate::dns::Dns;
use crate::notary::Registrar;
use crate::pipeline_engine::engine::PipelineEngine;
use crate::secrets::SecretStore;
use crate::services::ServicesFile;

#[derive(Clone)]
pub struct AntZookeeperState {
    pub root_dir: PathBuf,

    /// Every environment's secrets, in secrets-db under `root_dir`.
    pub secrets: SecretStore,

    pub services: ServicesFile,

    pub db: AntZooStorageClient,
    pub engine: Arc<PipelineEngine>,

    pub dns: Arc<Mutex<dyn Dns>>,
    pub acme_contact_email: String,
    /// The ACME directory certificates are asked for from.
    pub acme_url: String,

    pub rng: Arc<dyn Rng>,

    pub ant_host_agent_factory: Arc<Mutex<dyn AntHostAgentClientFactory>>,
    pub ant_gateway_config_factory: Arc<dyn AntGatewayConfigClientFactory>,

    /// Where projects' observability goes for the monitoring services to pick up.
    pub consul: Arc<Consul>,

    /// ant-zookeeper's own identity, service.ant-zookeeper.infra, which it reaches every
    /// ant-host-agent as: they serve only mutual TLS.
    pub identity: Files,

    /// ant-notary, which a project with an identity gets its entry from as it's replicated.
    pub registrar: Arc<dyn Registrar>,
}
