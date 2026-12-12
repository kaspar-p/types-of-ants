use std::path::Path;

use ant_library::host_architecture::HostArchitecture;
use http::Method;
use reqwest::{multipart::Form, Client};
use serde::{Deserialize, Serialize};
use tracing::error;

use crate::routes::{
    deployment::{GetDeploymentResponse, ListDeploymentsResponse, RetryRequest, RetryResponse},
    service::{UpsertRevisionRequest, UpsertRevisionResponse},
};

pub struct AntZookeeperClient {
    config: AntZookeeperClientConfig,
    client: reqwest::Client,
}

pub struct AntZookeeperClientConfig {
    pub tls: bool,
    pub endpoint: String,
}

impl AntZookeeperClient {
    pub fn new(config: AntZookeeperClientConfig) -> Self {
        Self {
            config,
            client: Client::new(),
        }
    }

    fn endpoint(&self, path: &str) -> String {
        format!(
            "http{}://{}{}",
            match self.config.tls {
                true => "s",
                false => "",
            },
            self.config.endpoint,
            path
        )
    }

    async fn send<Req: Serialize, Res: for<'a> Deserialize<'a>>(
        &self,
        method: Method,
        path: &str,
        req: Option<Req>,
    ) -> Result<Res, anyhow::Error> {
        let mut request = self.client.request(method.clone(), self.endpoint(path));
        if let Some(req) = req {
            request = request.json(&req);
        }
        let res = request.send().await?;

        if !res.status().is_success() {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            let msg = format!(
                "{} {} failed with {}: {}",
                method.as_str(),
                self.endpoint(path),
                status,
                body
            );
            error!("ANT-ERR-067: {}", msg);
            return Err(anyhow::Error::msg(msg));
        }

        let body = res.bytes().await?;
        // Some routes answer 200 with no body, read as JSON null.
        Ok(serde_json::from_slice(if body.is_empty() {
            b"null"
        } else {
            &body
        })?)
    }

    pub async fn upsert_revision(
        &self,
        req: UpsertRevisionRequest,
    ) -> Result<UpsertRevisionResponse, anyhow::Error> {
        self.send(Method::POST, "/service/revision", Some(req))
            .await
    }

    /// Every service with its latest finished deployment and those in flight.
    pub async fn list_deployments(&self) -> Result<ListDeploymentsResponse, anyhow::Error> {
        self.send(Method::GET, "/deployment/deployments", None::<()>)
            .await
    }

    pub async fn get_deployment(
        &self,
        deployment_id: &str,
    ) -> Result<GetDeploymentResponse, anyhow::Error> {
        self.send(
            Method::GET,
            &format!("/deployment/deployment/{deployment_id}"),
            None::<()>,
        )
        .await
    }

    /// Runs a failed step of a deployment again.
    pub async fn retry(&self, node_id: &str) -> Result<RetryResponse, anyhow::Error> {
        self.send(
            Method::POST,
            "/deployment/retry",
            Some(RetryRequest {
                node_id: node_id.to_string(),
            }),
        )
        .await
    }

    pub async fn cancel_deployment(&self, deployment_id: &str) -> Result<(), anyhow::Error> {
        self.send(
            Method::POST,
            &format!("/deployment/deployment/{deployment_id}/cancel"),
            None::<()>,
        )
        .await
    }

    pub async fn register_artifact(
        &self,
        revision: &str,
        project: &str,
        arch: &HostArchitecture,
        version: &str,
        file_path: &Path,
    ) -> Result<(), anyhow::Error> {
        let req = Form::new().file("file", file_path).await.unwrap();

        let path = "/service/artifact";

        let res = self
            .client
            .request(Method::POST, self.endpoint(path))
            .header("x-ant-revision", revision)
            .header("x-ant-project", project)
            .header("x-ant-architecture", arch.as_str())
            .header("x-ant-version", version)
            .multipart(req)
            .send()
            .await?;

        if !res.status().is_success() {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            let msg = format!(
                "POST {} failed with {}: {}",
                self.endpoint(path),
                status,
                body
            );
            error!("ANT-ERR-068: {}", msg);
            return Err(anyhow::Error::msg(msg));
        }

        Ok(())
    }
}
