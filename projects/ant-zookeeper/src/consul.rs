//! Consul: its key-value store, where ant-zookeeper leaves config for services that follow it with
//! consul-template, and its catalog, where it finds what's registered. ant-zookeeper isn't in the
//! cluster, it asks a host's agent over the LAN, over mutual TLS as its identity: an agent serves
//! plain HTTP to its own host alone.

use std::collections::HashMap;

use ant_library::{identity, sd::Role, tls};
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
}

pub struct Consul {
    /// Agents' addresses, e.g. antworker001.hosts.typesofants.org, tried in order: any one forwards
    /// to the servers.
    hosts: Vec<String>,
    /// The API's https URL, which every agent serves as ant-matchmaker in the infra role.
    base: String,
    /// ant-zookeeper's identity, read again for each request, so a renewed one is used.
    files: tls::Files,
}

impl Consul {
    /// The agents on `hosts`, their API on `port`, asked as the identity in `files`.
    pub fn new(hosts: Vec<String>, port: u16, files: tls::Files) -> Self {
        let name = identity::service_name("ant-matchmaker", Role::Infra.as_str());
        Self {
            hosts,
            base: format!("https://{name}:{port}"),
            files,
        }
    }

    /// The first agent that answers, its answer. `request` is given a client dialing the agent,
    /// and the API's URL.
    async fn send(
        &self,
        request: impl Fn(&Client, &str) -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, anyhow::Error> {
        let mut last = None;
        for host in &self.hosts {
            let client = tls::client(&self.files, host)?;
            match request(&client, &self.base).send().await {
                Ok(res) => return Ok(res),
                Err(e) => {
                    warn!(
                        "ANT-ERR-168: Consul at {host} unreachable: {}",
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
            .send(|client, endpoint| {
                client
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
            .send(|client, endpoint| client.delete(format!("{endpoint}/v1/kv/{key}")))
            .await?;
        if !res.status().is_success() {
            anyhow::bail!("delete {key}: {} {}", res.status(), res.text().await?);
        }
        Ok(())
    }

    /// The value at `key`, none if there's no such key.
    pub async fn get(&self, key: &str) -> Result<Option<String>, anyhow::Error> {
        let res = self
            .send(|client, endpoint| client.get(format!("{endpoint}/v1/kv/{key}?raw")))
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
            .catalog(|client, endpoint| {
                client
                    .get(format!("{endpoint}/v1/catalog/services"))
                    .query(&[("filter", &filter)])
            })
            .await?;

        let mut databases = Vec::new();
        for project in services.into_keys() {
            let instances: Vec<CatalogService> = self
                .catalog(|client, endpoint| {
                    client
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

    /// A catalog query's answer, from the first agent that answers.
    async fn catalog<T: serde::de::DeserializeOwned>(
        &self,
        request: impl Fn(&Client, &str) -> reqwest::RequestBuilder,
    ) -> Result<T, anyhow::Error> {
        let res = self.send(request).await?;
        if !res.status().is_success() {
            anyhow::bail!("catalog: {} {}", res.status(), res.text().await?);
        }
        Ok(serde_json::from_str(&res.text().await?)?)
    }
}
