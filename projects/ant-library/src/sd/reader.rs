use rs_consul::{Consul, ConsulError, GetServiceNodesRequest, QueryOptions};

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::{collections::HashMap, time::Duration};
use tokio::sync::RwLock;
use tokio::task::JoinHandle;
use tracing::{error, info};

use super::Role;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceEndpoint {
    pub node: String,
    pub address: String,
    pub port: u16,
}

/// An instance of a service in Consul's catalog, whether or not it's healthy, with its meta.
#[derive(Debug, Clone)]
pub struct ServiceInstance {
    pub node: String,
    pub address: String,
    pub port: u16,
    pub meta: HashMap<String, String>,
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
}

impl std::fmt::Display for ServiceEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}:{})", self.node, self.address, self.port)
    }
}

#[derive(Clone)]
/// Use typesofants' Consul deployments to discover the (IP, Port) pairs of services on other hosts.
pub struct ServiceDiscovery {
    consul: Arc<Consul>,

    /// Map of service-id to the task that keeps cache refreshed
    refreshers: Arc<RwLock<HashMap<String, JoinHandle<()>>>>,

    /// Map of service-id and service endpoints
    cache: Arc<RwLock<HashMap<String, Vec<ServiceEndpoint>>>>,

    /// URL-encoded Consul filter: only instances of this caller's role, or infrastructure.
    filter: Arc<String>,

    /// `filter`, for the catalog, which names a service's meta `ServiceMeta`.
    catalog_filter: Arc<String>,

    /// The local agent's HTTP API, for what rs-consul doesn't read, like a service's meta.
    consul_address: Arc<String>,

    /// The caller's role, which the instances it finds are of, or infrastructure.
    role: Role,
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
    #[serde(default)]
    meta: HashMap<String, String>,
}

/// Consul's filter expression for the instances `role` may use. rs-consul appends the filter to the
/// URL as is, so it's encoded here.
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
        info!("init service discovery on port {ant_matchmaker_http_port} for role {role}");
        // rs-consul builds a hyper-rustls HTTPS connector even for HTTP addresses.
        // rustls 0.23 requires an explicit CryptoProvider when more than one is built in;
        // install aws-lc-rs's, which prefers the hybrid post-quantum key exchange
        // (X25519MLKEM768), here so any caller doesn't need to know about this detail.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let consul_address = format!("http://localhost:{ant_matchmaker_http_port}");
        let consul = Consul::new(rs_consul::Config {
            address: consul_address.clone(),
            ..Default::default()
        });

        Self {
            consul: Arc::new(consul),
            refreshers: Arc::new(RwLock::new(HashMap::new())),
            cache: Arc::new(RwLock::new(HashMap::new())),
            filter: Arc::new(role_filter(role, "Service.Meta")),
            catalog_filter: Arc::new(role_filter(role, "ServiceMeta")),
            consul_address: Arc::new(consul_address),
            role,
        }
    }

    /// Where `database`'s hand listens: the database's host, at the `hand_port` in its meta. None
    /// when no healthy instance of the database in this role has a hand. Asked of Consul each time,
    /// not cached: it's read once a backup.
    pub async fn resolve_hand(
        &self,
        database: &str,
    ) -> Result<Option<ServiceEndpoint>, anyhow::Error> {
        let entries: Vec<HealthEntry> = reqwest::get(format!(
            "{}/v1/health/service/{database}?passing=true&filter={}",
            self.consul_address, self.filter
        ))
        .await?
        .error_for_status()?
        .json()
        .await?;

        for entry in entries {
            let Some(port) = entry.service.meta.get(super::writer::HAND_PORT_META) else {
                continue;
            };
            let port = port.parse::<u16>().map_err(|e| {
                anyhow::anyhow!(
                    "{database}'s {}: {port}: {e}",
                    super::writer::HAND_PORT_META
                )
            })?;
            let address = Some(entry.service.address)
                .filter(|s| !s.is_empty())
                .unwrap_or(entry.node.address);

            return Ok(Some(ServiceEndpoint {
                node: entry.node.node,
                address,
                port,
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
    ) -> Result<Vec<ServiceInstance>, anyhow::Error> {
        let entries: Vec<CatalogEntry> = reqwest::get(format!(
            "{}/v1/catalog/service/{service}?filter={}",
            self.consul_address, self.catalog_filter
        ))
        .await?
        .error_for_status()?
        .json()
        .await?;

        Ok(entries
            .into_iter()
            .map(|entry| ServiceInstance {
                node: entry.node,
                address: Some(entry.service_address)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(entry.address),
                port: entry.service_port,
                meta: entry.service_meta,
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
        let services: HashMap<String, Vec<String>> = reqwest::get(format!(
            "{}/v1/catalog/services?filter={filter}",
            self.consul_address
        ))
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

    pub async fn resolve(&self, service: &str) -> Option<ServiceEndpoint> {
        self.resolve_all(service).await.into_iter().next()
    }

    async fn fetch_endpoints(
        consul: Arc<Consul>,
        cache: Arc<RwLock<HashMap<String, Vec<ServiceEndpoint>>>>,
        filter: &str,
        service: &str,
        index: Option<u64>,
    ) -> Result<u64, ConsulError> {
        let nodes = consul
            .get_service_nodes(
                GetServiceNodesRequest {
                    service,
                    passing: true,
                    filter: Some(filter),
                    ..Default::default()
                },
                Some(QueryOptions {
                    // If index is requested, then wait for a polling query
                    index,
                    wait: index.map(|_| Duration::from_secs(30)),
                    ..Default::default()
                }),
            )
            .await?;
        if nodes.index == 0 {
            error!(
                "ANT-ERR-042: Hashicorp documentation insists that a returned index will always be greater \
                 than zero, got: {}",
                nodes.index
            );
        }

        let endpoints: Vec<ServiceEndpoint> = nodes
            .response
            .into_iter()
            .map(|node| {
                // The "service address" is really an override, only if the client sets it
                let address = Some(node.service.address)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(node.node.address);

                ServiceEndpoint {
                    node: node.node.node,
                    address,
                    port: node.service.port,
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
            if nodes.index < index {
                return Ok(0);
            }
        }

        Ok(nodes.index)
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
            self.consul.clone(),
            self.cache.clone(),
            &self.filter,
            service,
            None,
        )
        .await
        {
            error!(
                "ANT-ERR-043: Failed to fetch [{service}] endpoints, but ignoring error: {}",
                crate::errors::chain(&e)
            )
        }

        info!("Spawning background worker...");
        // Spawn background watcher (blocking query loop)
        let consul = self.consul.clone();
        let cache = self.cache.clone();
        let filter = self.filter.clone();
        let service2 = service.to_string().clone();
        let handle = tokio::spawn(async move {
            let service3 = service2.clone();
            let mut index = 0u64;
            loop {
                match ServiceDiscovery::fetch_endpoints(
                    consul.clone(),
                    cache.clone(),
                    &filter,
                    &service3,
                    Some(index),
                )
                .await
                {
                    Ok(new_index) => index = new_index,
                    Err(ConsulError::TimeoutExceeded(_)) => {
                        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    }
                    Err(e) => {
                        error!(
                            "ANT-ERR-044: Failed to fetch [{}] endpoints: {}",
                            service2,
                            crate::errors::chain(&e)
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
