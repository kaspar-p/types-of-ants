use std::{path::PathBuf, sync::Arc};

use acme_lib::DirectoryUrl;
use ant_gateway_config::client::AntGatewayConfigClientFactory;
use ant_host_agent::client::AntHostAgentClientFactory;
use ant_library::services::Services;
use ant_zookeeper_db::AntZooStorageClient;
use tokio::sync::Mutex;

use crate::consul::ConsulKv;
use crate::dns::Dns;
use crate::pipeline_engine::engine::PipelineEngine;
use crate::secrets::SecretStore;

#[derive(Clone)]
pub struct AntZookeeperState {
    pub root_dir: PathBuf,

    /// Every environment's secrets, in secrets-db under `root_dir`.
    pub secrets: SecretStore,

    pub services: Arc<Services>,

    pub db: AntZooStorageClient,
    pub engine: Arc<PipelineEngine>,

    pub dns: Arc<Mutex<dyn Dns>>,
    pub acme_contact_email: String,
    pub acme_url: DirectoryUrl<'static>,

    pub rng: rsa::rand_core::OsRng,

    pub ant_host_agent_factory: Arc<Mutex<dyn AntHostAgentClientFactory>>,
    pub ant_gateway_config_factory: Arc<dyn AntGatewayConfigClientFactory>,

    /// Where projects' observability goes for the monitoring services to pick up.
    pub consul: Arc<ConsulKv>,
}
