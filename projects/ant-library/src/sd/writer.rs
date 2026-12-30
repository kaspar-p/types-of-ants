use std::collections::HashMap;

use reqwest::Client;

use rs_consul::{DeregisterEntityPayload, RegisterEntityPayload, RegisterEntityService};
use serde::{Deserialize, Serialize};
use tracing::{debug, error};

use super::Role;

/// Marks the services typesofants deploys, as opposed to ones registered on an agent by hand.
pub(crate) const SERVICE_TAG: &str = "typesofants:service";

/// The service meta key holding a database's hand's port.
pub(crate) const HAND_PORT_META: &str = "hand_port";

/// The service meta key holding the scheme a service's port is reached with, like "http".
pub const SCHEME_META: &str = "scheme";

/// The service meta key holding the scheme a database's hand is reached with, like its
/// `SCHEME_META`.
pub const HAND_SCHEME_META: &str = "hand_scheme";

/// The service meta key holding the scheme Prometheus scrapes a service's metrics with, when it
/// isn't http.
pub const METRICS_SCHEME_META: &str = "metrics_scheme";

#[derive(Debug)]
pub struct ServiceDiscoveryWriter {
    consul_endpoint: String,
    client: Client,
}

/// From: https://developer.hashicorp.com/consul/api-docs/agent/service#json-request-body-schema
/// Can't use the one from rs_consul because it doesn't work, for some reason doesn't set the Address
/// correctly: https://github.com/Roblox/rs-consul
///
/// But keep this struct private.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RegisterServiceRequest {
    name: String,
    address: Option<String>,
    tags: Vec<String>,
    meta: HashMap<String, String>,
    port: u16,
}

/// One entry of the agent's /v1/agent/services response.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AgentService {
    #[serde(rename = "ID")]
    id: String,
    tags: Vec<String>,
}

/// Where a service serves its Prometheus metrics, from its anthill.json's `ports.metrics`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricsEndpoint {
    pub port: u16,
    /// None for the usual /metrics.
    pub path: Option<String>,
}

/// What a service registers besides its name, port and role.
#[derive(Debug, Default)]
pub struct Registration<'a> {
    /// Like "postgres" or "webservice".
    pub archetype: Option<&'a str>,
    pub metrics: Option<&'a MetricsEndpoint>,
    pub hand_port: Option<u16>,
    /// Whether its port serves mutual TLS, anthill.json `tls`.
    pub tls: bool,
}

/// `role` scopes lookups to a part of the fleet, `archetype` (e.g. "postgres") lets tooling like
/// Prometheus find every service of a kind, and `metrics` tells Prometheus where to scrape: a
/// service's port is the one its consumers use, which isn't always where its metrics are.
/// `hand_port` is where a database's hand listens, on the database's host. A service is reached with plain
/// HTTP, its `scheme`, and one serving mutual TLS, `tls`, with `https`: its callers choose by it.
/// A database has no scheme, its clients negotiate TLS with Postgres itself; its hand's is its
/// `hand_scheme`, `https` for a database with an identity, which its hand serves mutual TLS as.
/// Metrics served on `port` itself, when it serves mutual TLS, are scraped with `https`, their
/// `metrics_scheme`, like ant-matchmaker's: a metrics port of its own is plain http.
fn service_meta(role: Role, port: u16, registration: &Registration) -> HashMap<String, String> {
    let Registration {
        archetype,
        metrics,
        hand_port,
        tls,
    } = *registration;
    let mut meta = HashMap::from([("role".to_string(), role.to_string())]);
    if let Some(archetype) = archetype {
        meta.insert("archetype".to_string(), archetype.to_string());
    }
    if archetype != Some("postgres") {
        let scheme = if tls { "https" } else { "http" };
        meta.insert(SCHEME_META.to_string(), scheme.to_string());
    }
    if let Some(metrics) = metrics {
        meta.insert("metrics_port".to_string(), metrics.port.to_string());
        if let Some(path) = &metrics.path {
            meta.insert("metrics_path".to_string(), path.clone());
        }
        if tls && metrics.port == port {
            meta.insert(METRICS_SCHEME_META.to_string(), "https".to_string());
        }
    }
    if let Some(port) = hand_port {
        meta.insert(HAND_PORT_META.to_string(), port.to_string());
        let scheme = if tls { "https" } else { "http" };
        meta.insert(HAND_SCHEME_META.to_string(), scheme.to_string());
    }
    meta
}

impl ServiceDiscoveryWriter {
    pub fn new(port: u16) -> Self {
        let consul_endpoint = format!("http://localhost:{port}");
        Self {
            consul_endpoint: consul_endpoint.clone(),
            client: Client::new(),
        }
    }

    pub async fn healthy(&self) -> bool {
        match reqwest::get(format!("{}/v1/agent/self", self.consul_endpoint))
            .await
            .and_then(|r| r.error_for_status())
        {
            Ok(_) => true,
            Err(e) => {
                error!(
                    "ANT-ERR-045: ant-matchmaker consul endpoint not healthy: {}",
                    crate::errors::chain(&e)
                );
                false
            }
        }
    }

    async fn register_service(&self, req: RegisterServiceRequest) -> Result<(), anyhow::Error> {
        debug!("[consul register request] {}", serde_json::to_string(&req)?);
        let res = self
            .client
            .put(format!(
                "{}/v1/agent/service/register",
                self.consul_endpoint
            ))
            .json(&req)
            .send()
            .await?
            .error_for_status()?;

        let raw: String = res.text().await?;
        debug!("[consul register response] {}", raw);

        Ok(())
    }

    pub async fn register_remote_service(
        &self,
        service: &str,
        node_name: &str,
        host: &str,
        port: u16,
        role: Role,
    ) -> Result<(), anyhow::Error> {
        let req = RegisterEntityPayload {
            Node: node_name.to_string(),
            Address: host.to_string(),
            NodeMeta: HashMap::new(),
            ID: None,
            Service: Some(RegisterEntityService {
                Namespace: None,
                Service: service.to_string(),
                ID: None,
                TaggedAddresses: HashMap::new(),
                Tags: vec![],
                // Only its role: how it's reached is its owner's to say.
                Meta: HashMap::from([("role".to_string(), role.to_string())]),
                Port: Some(port),
            }),
            TaggedAddresses: HashMap::new(),
            Checks: vec![],
            SkipNodeUpdate: None,
            Datacenter: None,
        };
        debug!(
            "[consul catalog register request] {}",
            serde_json::to_string(&req)?
        );
        let res = self
            .client
            .put(format!("{}/v1/catalog/register", self.consul_endpoint))
            .json(&req)
            .send()
            .await?
            .error_for_status()?;

        let raw: String = res.text().await?;
        debug!("[consul catalog register response] {}", raw);

        Ok(())
    }

    pub async fn deregister_remote_service(
        &self,
        service: &str,
        node_name: &str,
    ) -> Result<(), anyhow::Error> {
        let req = DeregisterEntityPayload {
            Namespace: None,
            Node: Some(node_name.to_string()),
            ServiceID: Some(service.to_string()),
            CheckID: None,
            Datacenter: None,
        };
        debug!(
            "[consul catalog deregister request] {}",
            serde_json::to_string(&req)?
        );
        let res = self
            .client
            .put(format!("{}/v1/catalog/deregister", self.consul_endpoint))
            .json(&req)
            .send()
            .await?
            .error_for_status()?;

        let raw: String = res.text().await?;
        debug!("[consul catalog deregister response] {}", raw);

        Ok(())
    }

    pub async fn register_local_service(
        &self,
        service: &str,
        port: u16,
        role: Role,
        registration: Registration<'_>,
    ) -> Result<(), anyhow::Error> {
        let req = RegisterServiceRequest {
            address: None,
            name: service.to_string(),
            port,
            tags: vec![SERVICE_TAG.to_string()],
            meta: service_meta(role, port, &registration),
        };

        self.register_service(req).await
    }

    /// The IDs of the typesofants services registered on this agent, sorted. Services registered by
    /// hand without the tag, and catalog entries on other nodes, are not included.
    pub async fn list_local_services(&self) -> Result<Vec<String>, anyhow::Error> {
        let services: HashMap<String, AgentService> = self
            .client
            .get(format!("{}/v1/agent/services", self.consul_endpoint))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let mut ids: Vec<String> = services
            .into_values()
            .filter(|s| s.tags.iter().any(|t| t == SERVICE_TAG))
            .map(|s| s.id)
            .collect();
        ids.sort();

        Ok(ids)
    }

    /// Succeeds when the service isn't registered, so stopping a service can be repeated.
    pub async fn deregister_local_service(&self, service: &str) -> Result<(), anyhow::Error> {
        debug!("[consul deregister request] {}", service);
        let res = self
            .client
            .put(format!(
                "{}/v1/agent/service/deregister/{}",
                self.consul_endpoint, service
            ))
            .send()
            .await?;
        if res.status() == reqwest::StatusCode::NOT_FOUND {
            debug!("[consul deregister response] {service} was not registered");
            return Ok(());
        }
        let res = res.error_for_status()?;

        let raw: String = res.text().await?;
        debug!("[consul deregister response] {}", raw);

        Ok(())
    }
}
