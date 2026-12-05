//! Consul's key-value store, where ant-zookeeper leaves config for services that follow it with
//! consul-template. ant-zookeeper isn't in the cluster, it asks a host's agent over the LAN.

use anyhow::Context;
use reqwest::{Client, StatusCode};
use tracing::warn;

pub struct ConsulKv {
    /// Agents' HTTP APIs, e.g. http://antworker001.hosts.typesofants.org:3245, tried in order: any
    /// one forwards to the servers.
    endpoints: Vec<String>,
    client: Client,
}

impl ConsulKv {
    pub fn new(endpoints: Vec<String>) -> Self {
        Self {
            endpoints,
            client: Client::new(),
        }
    }

    /// The first agent that answers, its answer.
    async fn send(
        &self,
        request: impl Fn(&str) -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, anyhow::Error> {
        let mut last = None;
        for endpoint in &self.endpoints {
            match request(endpoint).send().await {
                Ok(res) => return Ok(res),
                Err(e) => {
                    warn!(
                        "ANT-ERR-168: Consul at {endpoint} unreachable: {}",
                        ant_library::errors::chain(&e)
                    );
                    last = Some(e);
                }
            }
        }
        match last {
            Some(e) => Err(e).context("no Consul agent answered"),
            None => anyhow::bail!("no Consul agent to ask"),
        }
    }

    pub async fn put(&self, key: &str, value: &str) -> Result<(), anyhow::Error> {
        let res = self
            .send(|endpoint| {
                self.client
                    .put(format!("{endpoint}/v1/kv/{key}"))
                    .body(value.to_string())
            })
            .await?;
        if !res.status().is_success() {
            anyhow::bail!("put {key}: {} {}", res.status(), res.text().await?);
        }
        Ok(())
    }

    pub async fn delete(&self, key: &str) -> Result<(), anyhow::Error> {
        let res = self
            .send(|endpoint| self.client.delete(format!("{endpoint}/v1/kv/{key}")))
            .await?;
        if !res.status().is_success() {
            anyhow::bail!("delete {key}: {} {}", res.status(), res.text().await?);
        }
        Ok(())
    }

    /// The value at `key`, none if there's no such key.
    pub async fn get(&self, key: &str) -> Result<Option<String>, anyhow::Error> {
        let res = self
            .send(|endpoint| self.client.get(format!("{endpoint}/v1/kv/{key}?raw")))
            .await?;
        match res.status() {
            StatusCode::NOT_FOUND => Ok(None),
            s if s.is_success() => Ok(Some(res.text().await?)),
            s => anyhow::bail!("get {key}: {s} {}", res.text().await?),
        }
    }
}
