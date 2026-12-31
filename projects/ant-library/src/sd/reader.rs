use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use tokio::sync::RwLock;
use tokio::task::JoinHandle;
use tracing::{error, info};

use super::Role;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceEndpoint {
    pub node: String,
    pub address: String,
    pub port: u16,
    /// Its registration's meta, like its `role` and `scheme`.
    #[serde(default)]
    pub meta: HashMap<String, String>,
    /// Its registration's tags.
    #[serde(default)]
    pub tags: Vec<String>,
}

impl ServiceEndpoint {
    /// Whether typesofants deployed it, so it serves as its identity, and isn't one registered by
    /// hand, like a friend's storage node serving its own public certificate.
    pub fn deployed(&self) -> bool {
        self.tags
            .iter()
            .any(|tag| tag == super::writer::SERVICE_TAG)
    }
}

/// One entry of Consul's /v1/catalog/service/{service} response, only what's read of it.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CatalogEntry {
    node: String,
    address: String,
    service_address: String,
    service_port: u16,
    #[serde(default)]
    service_meta: HashMap<String, String>,
    #[serde(default)]
    service_tags: Vec<String>,
}

impl std::fmt::Display for ServiceEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}:{})", self.node, self.address, self.port)
    }
}

#[derive(Clone)]
/// Use typesofants' Consul deployments to discover the (IP, Port) pairs of services on other hosts.
pub struct ServiceDiscovery {
    /// Asks `consul_address`.
    client: reqwest::Client,

    /// Map of service-id to the task that keeps cache refreshed
    refreshers: Arc<RwLock<HashMap<String, JoinHandle<()>>>>,

    /// Map of service-id and service endpoints
    cache: Arc<RwLock<HashMap<String, Vec<ServiceEndpoint>>>>,

    /// URL-encoded Consul filter: only instances of this caller's role, or infrastructure.
    filter: Arc<String>,

    /// `filter`, for the catalog, which names a service's meta `ServiceMeta`.
    catalog_filter: Arc<String>,

    /// The agent asked: the host's own, or for the laptop a server's.
    consul_address: Arc<String>,

    /// The caller's role, which the instances it finds are of, or infrastructure.
    role: Role,

    /// This host's own addresses: an instance at one of them runs here.
    own: Arc<HashSet<String>>,
}

/// This host's own addresses, none if they can't be read: then every instance is another host's.
fn own_addresses() -> HashSet<String> {
    match if_addrs::get_if_addrs() {
        Ok(interfaces) => interfaces.iter().map(|i| i.ip().to_string()).collect(),
        Err(e) => {
            error!(
                "ANT-ERR-226: reading this host's addresses: {}",
                crate::errors::chain(&e)
            );
            HashSet::new()
        }
    }
}

/// Any one of `endpoints` at random, preferring those on this host.
fn pick(endpoints: Vec<ServiceEndpoint>, own: &HashSet<String>) -> Option<ServiceEndpoint> {
    use rand::seq::IndexedRandom;

    let (here, elsewhere): (Vec<_>, Vec<_>) = endpoints
        .into_iter()
        .partition(|e| own.contains(&e.address));
    let pool = if here.is_empty() { elsewhere } else { here };
    pool.choose(&mut rand::rng()).cloned()
}

/// One entry of Consul's /v1/health/service/{service} response, only what's read of it.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct HealthEntry {
    node: HealthNode,
    service: HealthService,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct HealthNode {
    node: String,
    address: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct HealthService {
    address: String,
    port: u16,
    #[serde(default)]
    meta: HashMap<String, String>,
    #[serde(default)]
    tags: Vec<String>,
}

/// Consul's filter expression for the instances `role` may use, encoded for a URL.
/// `meta` is where the endpoint asked keeps a service's meta: `Service.Meta` for health,
/// `ServiceMeta` for the catalog.
fn role_filter(role: Role, meta: &str) -> String {
    let expression = format!(
        "{meta}.role == \"{role}\" or {meta}.role == \"{}\"",
        Role::Infra
    );
    expression
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'-' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

impl ServiceDiscovery {
    /// Lookups only return instances registered with `role`, the caller's environment, or with
    /// the infra role, which serves every environment.
    pub fn new(ant_matchmaker_http_port: u16, role: Role) -> Self {
        Self::at(
            format!("http://localhost:{ant_matchmaker_http_port}"),
            reqwest::Client::new(),
            role,
        )
    }

    /// Asks the agent at `consul_address`, like `https://service.ant-matchmaker.infra:3245`, with
    /// `client`: the laptop, which has no agent of its own, asks a server's over mutual TLS.
    pub fn at(consul_address: String, client: reqwest::Client, role: Role) -> Self {
        info!("init service discovery at {consul_address} for role {role}");
        // rustls 0.23 requires an explicit CryptoProvider when more than one is built in;
        // install aws-lc-rs's, which prefers the hybrid post-quantum key exchange
        // (X25519MLKEM768), here so any caller doesn't need to know about this detail.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

        Self {
            client,
            refreshers: Arc::new(RwLock::new(HashMap::new())),
            cache: Arc::new(RwLock::new(HashMap::new())),
            filter: Arc::new(role_filter(role, "Service.Meta")),
            catalog_filter: Arc::new(role_filter(role, "ServiceMeta")),
            consul_address: Arc::new(consul_address),
            role,
            own: Arc::new(own_addresses()),
        }
    }

    /// Where `database`'s hand listens: the database's host, at the `hand_port` in its meta. None
    /// when no healthy instance of the database in this role has a hand. Asked of Consul each time,
    /// not cached: it's read once a backup.
    pub async fn resolve_hand(
        &self,
        database: &str,
    ) -> Result<Option<ServiceEndpoint>, anyhow::Error> {
        let entries: Vec<HealthEntry> = self
            .client
            .get(format!(
                "{}/v1/health/service/{database}?passing=true&filter={}",
                self.consul_address, self.filter
            ))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        for entry in entries {
            let Some(port) = entry.service.meta.get(super::writer::HAND_PORT_META) else {
                continue;
            };
            let port = port.parse::<u16>().with_context(|| {
                format!("{database}'s {}: {port}", super::writer::HAND_PORT_META)
            })?;
            let address = Some(entry.service.address)
                .filter(|s| !s.is_empty())
                .unwrap_or(entry.node.address);

            return Ok(Some(ServiceEndpoint {
                node: entry.node.node,
                address,
                port,
                meta: entry.service.meta,
                tags: entry.service.tags,
            }));
        }

        Ok(None)
    }

    /// Every instance of `service` in this role in Consul's catalog, healthy or not: nodes outside
    /// the fleet have no agent, so nothing checks their health. Asked of Consul each time, not
    /// cached.
    pub async fn resolve_catalog(
        &self,
        service: &str,
    ) -> Result<Vec<ServiceEndpoint>, anyhow::Error> {
        let entries: Vec<CatalogEntry> = self
            .client
            .get(format!(
                "{}/v1/catalog/service/{service}?filter={}",
                self.consul_address, self.catalog_filter
            ))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        Ok(entries
            .into_iter()
            .map(|entry| ServiceEndpoint {
                node: entry.node,
                address: Some(entry.service_address)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(entry.address),
                port: entry.service_port,
                meta: entry.service_meta,
                tags: entry.service_tags,
            })
            .collect())
    }

    /// Every postgres database in this role, by name, sorted: what ant-backing-it-up backs up.
    /// Asked of Consul each time, not cached.
    pub async fn databases(&self) -> Result<Vec<String>, anyhow::Error> {
        let filter = format!(
            "ServiceMeta.archetype%20%3D%3D%20%22postgres%22%20and%20({})",
            self.catalog_filter
        );
        let services: HashMap<String, Vec<String>> = self
            .client
            .get(format!(
                "{}/v1/catalog/services?filter={filter}",
                self.consul_address
            ))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let mut databases: Vec<String> = services.into_keys().collect();
        databases.sort();
        Ok(databases)
    }

    /// The caller's role: a service it finds in its own role is named for that role.
    pub fn role(&self) -> Role {
        self.role
    }

    /// One healthy instance of `service`: one on this host if any runs here, which a call reaches
    /// without crossing the network, and otherwise any other. Picked at random each call: Consul
    /// lists instances in the same order to every caller, so taking the first would send them all
    /// to one.
    pub async fn resolve(&self, service: &str) -> Option<ServiceEndpoint> {
        pick(self.resolve_all(service).await, &self.own)
    }

    /// Reads `service`'s healthy instances into `cache`, waiting up to 30 seconds for a change
    /// past `index` when given (Consul's blocking query). Returns the index to wait past next.
    async fn fetch_endpoints(
        client: &reqwest::Client,
        consul_address: &str,
        cache: Arc<RwLock<HashMap<String, Vec<ServiceEndpoint>>>>,
        filter: &str,
        service: &str,
        index: Option<u64>,
    ) -> Result<u64, anyhow::Error> {
        let mut url =
            format!("{consul_address}/v1/health/service/{service}?passing=true&filter={filter}");
        if let Some(index) = index {
            url.push_str(&format!("&index={index}&wait=30s"));
        }
        let res = client
            // Past Consul's own wait, with its jitter of up to wait/16.
            .get(url)
            .timeout(Duration::from_secs(40))
            .send()
            .await?
            .error_for_status()?;
        let new_index: u64 = res
            .headers()
            .get("X-Consul-Index")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if new_index == 0 {
            error!(
                "ANT-ERR-042: Hashicorp documentation insists that a returned index will always be greater \
                 than zero, got: {new_index}"
            );
        }
        let entries: Vec<HealthEntry> = res.json().await?;

        let endpoints: Vec<ServiceEndpoint> = entries
            .into_iter()
            .map(|entry| {
                // The "service address" is really an override, only if the client sets it
                let address = Some(entry.service.address)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(entry.node.address);

                ServiceEndpoint {
                    node: entry.node.node,
                    address,
                    port: entry.service.port,
                    meta: entry.service.meta,
                    tags: entry.service.tags,
                }
            })
            .collect();

        let endpoints_str = endpoints
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        info!("Discovered [{service}] => [{endpoints_str}]");
        cache.write().await.insert(service.to_string(), endpoints);

        // The documentation: https://developer.hashicorp.com/consul/api-docs/features/blocking#implementation-details
        // lists this as a failure mode: if the index returned is every less than the previous, reset the entire counter.
        if let Some(index) = index {
            if new_index < index {
                return Ok(0);
            }
        }

        Ok(new_index)
    }

    /// Spawns a background task to watch updates for `service_id`, or does nothing if already exists.
    async fn ensure_refreshing(&self, service: &str) -> () {
        {
            // Idempotency.
            if self.refreshers.read().await.contains_key(service) {
                return;
            }
        }

        // Initial fetch, ignore errors if they happen
        info!("Fetching initial endpoints...");
        if let Err(e) = ServiceDiscovery::fetch_endpoints(
            &self.client,
            &self.consul_address,
            self.cache.clone(),
            &self.filter,
            service,
            None,
        )
        .await
        {
            error!(
                "ANT-ERR-043: Failed to fetch [{service}] endpoints, but ignoring error: {}",
                format!("{e:#}")
            )
        }

        info!("Spawning background worker...");
        // Spawn background watcher (blocking query loop)
        let client = self.client.clone();
        let consul_address = self.consul_address.clone();
        let cache = self.cache.clone();
        let filter = self.filter.clone();
        let service2 = service.to_string().clone();
        let handle = tokio::spawn(async move {
            let service3 = service2.clone();
            let mut index = 0u64;
            loop {
                match ServiceDiscovery::fetch_endpoints(
                    &client,
                    &consul_address,
                    cache.clone(),
                    &filter,
                    &service3,
                    Some(index),
                )
                .await
                {
                    Ok(new_index) => index = new_index,
                    Err(e) => {
                        error!(
                            "ANT-ERR-044: Failed to fetch [{}] endpoints: {}",
                            service2,
                            format!("{e:#}")
                        );
                        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    }
                }
            }
        });

        self.refreshers
            .write()
            .await
            .insert(service.to_string(), handle);
    }

    pub async fn resolve_all(&self, service: &str) -> Vec<ServiceEndpoint> {
        {
            let cache = self.cache.read().await;
            if let Some(endpoints) = cache.get(service) {
                return endpoints.clone();
            }
        }

        self.ensure_refreshing(service).await;

        let cache = self.cache.read().await;
        cache.get(service).cloned().unwrap_or_default()
    }

    pub async fn stop_refreshing(&self, service: &str) {
        let mut refreshers = self.refreshers.write().await;
        if let Some(handle) = refreshers.remove(service) {
            handle.abort();
        }
        self.cache.write().await.remove(service);
    }

    pub async fn shutdown(&self) {
        let mut refreshers = self.refreshers.write().await;
        for (_, handle) in refreshers.drain() {
            handle.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Role, ServiceDiscovery};

    /// Every service's TLS goes through the provider service discovery installs, so it has to
    /// prefer the hybrid post-quantum key exchange.
    #[tokio::test]
    async fn service_discovery_installs_a_post_quantum_crypto_provider() {
        let _sd = ServiceDiscovery::new(1, Role::Dev);

        let provider = rustls::crypto::CryptoProvider::get_default().unwrap();
        assert_eq!(
            provider.kx_groups[0].name(),
            rustls::NamedGroup::X25519MLKEM768
        );
    }
}
