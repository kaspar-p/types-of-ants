//! Consul: its key-value store, where ant-zookeeper leaves config for services that follow it with
//! consul-template, and its catalog, where it finds what's registered. ant-zookeeper isn't in the
//! cluster, it asks a host's agent over the LAN.

use std::collections::HashMap;

use ant_library::sd::{writer::SCHEME_META, Role};
use anyhow::Context;
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use tracing::warn;

/// A postgres database ant-host-agent registered in Consul, where it's reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredDatabase {
    pub project: String,
    pub address: String,
    pub port: u16,
}

/// One instance of a service in Consul's catalog, the fields read of it.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CatalogService {
    address: String,
    service_address: String,
    service_port: u16,
    #[serde(default)]
    service_meta: HashMap<String, String>,
}

pub struct Consul {
    /// Agents' HTTP APIs, e.g. http://antworker001.hosts.typesofants.org:3245, tried in order: any
    /// one forwards to the servers.
    endpoints: Vec<String>,
    client: Client,
}

impl Consul {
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

    /// Every postgres database registered in `role`, each the one instance of its project there.
    pub async fn databases(&self, role: Role) -> Result<Vec<RegisteredDatabase>, anyhow::Error> {
        let filter =
            format!(r#"ServiceMeta.archetype == "postgres" and ServiceMeta.role == "{role}""#);
        let services: HashMap<String, Vec<String>> = self
            .catalog(|endpoint| {
                self.client
                    .get(format!("{endpoint}/v1/catalog/services"))
                    .query(&[("filter", &filter)])
            })
            .await?;

        let mut databases = Vec::new();
        for project in services.into_keys() {
            let instances: Vec<CatalogService> = self
                .catalog(|endpoint| {
                    self.client
                        .get(format!("{endpoint}/v1/catalog/service/{project}"))
                        .query(&[("filter", &filter)])
                })
                .await?;
            let [instance] = instances.as_slice() else {
                anyhow::bail!(
                    "{} instances of {project} in {role}, a database runs on one host",
                    instances.len()
                );
            };
            databases.push(RegisteredDatabase {
                address: Some(&instance.service_address)
                    .filter(|a| !a.is_empty())
                    .unwrap_or(&instance.address)
                    .clone(),
                port: instance.service_port,
                project,
            });
        }
        Ok(databases)
    }

    /// The scheme `service`'s instance on `host` is reached with, its registered `scheme`; none
    /// when there's no instance there.
    pub async fn scheme(&self, service: &str, host: &str) -> Result<Option<String>, anyhow::Error> {
        let filter = format!(r#"Node == "{host}""#);
        let instances: Vec<CatalogService> = self
            .catalog(|endpoint| {
                self.client
                    .get(format!("{endpoint}/v1/catalog/service/{service}"))
                    .query(&[("filter", &filter)])
            })
            .await?;
        Ok(instances.into_iter().next().map(|instance| {
            instance
                .service_meta
                .get(SCHEME_META)
                .cloned()
                .unwrap_or_else(|| "http".to_string())
        }))
    }

    /// A catalog query's answer, from the first agent that answers.
    async fn catalog<T: serde::de::DeserializeOwned>(
        &self,
        request: impl Fn(&str) -> reqwest::RequestBuilder,
    ) -> Result<T, anyhow::Error> {
        let res = self.send(request).await?;
        if !res.status().is_success() {
            anyhow::bail!("catalog: {} {}", res.status(), res.text().await?);
        }
        Ok(serde_json::from_str(&res.text().await?)?)
    }
}
