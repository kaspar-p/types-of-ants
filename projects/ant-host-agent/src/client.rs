use async_trait::async_trait;
use reqwest::{
    multipart::{Form, Part},
    Body, Client,
};
use tracing::info;

use crate::routes::{
    secret::PutSecretRequest,
    service::{
        DisableServiceRequest, EnableServiceRequest, GetServiceRequest, GetServiceResponse,
        InstallServiceRequest,
    },
};

#[derive(Clone)]
pub struct AntHostAgentClient {
    pub client: Client,
    pub cfg: AntHostAgentClientConfig,
}

#[derive(Clone)]
pub struct AntHostAgentClientConfig {
    pub endpoint: String,
    pub port: u16,
    /// For an agent serving mutual TLS: the caller's identity, and the agent's name.
    pub tls: Option<ClientTls>,
}

#[derive(Clone)]
pub struct ClientTls {
    pub files: ant_library::tls::Files,
    /// The name the agent's certificate carries, like machine.antworker001.
    pub server_name: String,
}

impl AntHostAgentClient {
    pub fn new(cfg: AntHostAgentClientConfig) -> Result<Self, anyhow::Error> {
        let client = match &cfg.tls {
            Some(tls) => ant_library::tls::client(&tls.files, &cfg.endpoint)?,
            None => Client::new(),
        };
        Ok(Self { client, cfg })
    }

    fn endpoint(&self, path: &str) -> String {
        match &self.cfg.tls {
            Some(tls) => format!("https://{}:{}{path}", tls.server_name, self.cfg.port),
            None => format!("http://{}:{}{path}", self.cfg.endpoint, self.cfg.port),
        }
    }

    /// Streams the deployment file, never holding all of it in memory: a Docker project's is
    /// hundreds of MB.
    pub async fn register_service(
        &self,
        project: &str,
        version: &str,
        service_file: tokio::fs::File,
    ) -> Result<(), anyhow::Error> {
        let length = service_file.metadata().await?.len();
        let body = Body::wrap_stream(tokio_util::io::ReaderStream::new(service_file));
        let form = Form::new().part("file", Part::stream_with_length(body, length));

        self.client
            .post(self.endpoint("/service/service-registration"))
            .header("X-Ant-Service-Id", project)
            .header("X-Ant-Version", version)
            .multipart(form)
            .send()
            .await?
            .error_for_status()?;

        Ok(())
    }

    pub async fn install_service(&self, req: InstallServiceRequest) -> Result<(), anyhow::Error> {
        info!(
            "ant_host_agent POST /service/service-installation : {}",
            serde_json::to_string(&req)?
        );
        self.client
            .post(self.endpoint("/service/service-installation"))
            .json(&req)
            .send()
            .await?
            .error_for_status()?;

        Ok(())
    }

    pub async fn enable_service(&self, req: EnableServiceRequest) -> Result<(), anyhow::Error> {
        info!(
            "ant_host_agent POST /service/service : {}",
            serde_json::to_string(&req)?
        );
        self.client
            .post(self.endpoint("/service/service"))
            .json(&req)
            .send()
            .await?
            .error_for_status()?;

        Ok(())
    }

    pub async fn get_service(
        &self,
        req: GetServiceRequest,
    ) -> Result<GetServiceResponse, anyhow::Error> {
        Ok(self
            .client
            .get(self.endpoint("/service/service"))
            .query(&req)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }

    /// Sends the value as raw bytes, never decoded or logged.
    pub async fn put_secret(
        &self,
        req: PutSecretRequest,
        value: Vec<u8>,
    ) -> Result<(), anyhow::Error> {
        info!(
            "ant_host_agent POST /secret/secret : {} {}",
            req.service_id, req.name
        );
        self.client
            .post(self.endpoint("/secret/secret"))
            .query(&req)
            .header("Content-Type", "application/octet-stream")
            .body(value)
            .send()
            .await?
            .error_for_status()?;

        Ok(())
    }

    pub async fn disable_service(&self, req: DisableServiceRequest) -> Result<(), anyhow::Error> {
        info!(
            "ant_host_agent DELETE /service/service : {}",
            serde_json::to_string(&req)?
        );
        self.client
            .delete(self.endpoint("/service/service"))
            .json(&req)
            .send()
            .await?
            .error_for_status()?;

        Ok(())
    }
}

#[async_trait]
pub trait AntHostAgentClientFactory: Send {
    fn new_client(
        &self,
        cfg: AntHostAgentClientConfig,
    ) -> Result<AntHostAgentClient, anyhow::Error>;
}
pub struct RemoteAntHostAgentClientFactory;

impl AntHostAgentClientFactory for RemoteAntHostAgentClientFactory {
    fn new_client(
        &self,
        cfg: AntHostAgentClientConfig,
    ) -> Result<AntHostAgentClient, anyhow::Error> {
        AntHostAgentClient::new(cfg)
    }
}
