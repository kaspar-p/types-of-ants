use std::path::Path;

use ant_library::host_architecture::HostArchitecture;
use http::Method;
use reqwest::{multipart::Form, Client};
use serde::{Deserialize, Serialize};
use tracing::error;

use crate::routes::service::{UpsertRevisionRequest, UpsertRevisionResponse};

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
        path: &'static str,
        req: Req,
    ) -> Result<Res, anyhow::Error> {
        let res = self
            .client
            .request(method.clone(), &self.endpoint(path))
            .json(&req)
            .send()
            .await?;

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

        Ok(res.json::<Res>().await?)
    }

    pub async fn upsert_revision(
        &self,
        req: UpsertRevisionRequest,
    ) -> Result<UpsertRevisionResponse, anyhow::Error> {
        self.send(Method::POST, "/service/revision", req).await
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
