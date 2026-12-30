use std::{fmt::Display, str::FromStr};

use serde::{Deserialize, Serialize};
use strum::EnumCount;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Identifier(String);

impl Identifier {
    pub fn new(value: impl Into<String>) -> Result<Self, anyhow::Error> {
        let s = value.into();
        if s.is_empty() {
            anyhow::bail!("Identifier must not be empty");
        }
        if s.contains(':') {
            anyhow::bail!("Identifier must not contain ':': {s}");
        }
        Ok(Self(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for Identifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for Identifier {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl Serialize for Identifier {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Identifier {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::new(s).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, EnumCount)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DeploymentResource {
    /// The running service on a specific host.
    HostService {
        host_id: Identifier,
        service_id: Identifier,
    },
    /// Database schema migration for a service in an environment.
    DatabaseMigration {
        service_id: Identifier,
        environment: Identifier,
    },
    /// nginx routing config on the gateway for an environment.
    GatewayRouting { environment: Identifier },
    /// The DNS records of an environment's routes.
    RouteDns { environment: Identifier },
    /// A service's log metrics in an environment, in Consul.
    ObservabilityLogMetrics {
        service_id: Identifier,
        environment: Identifier,
    },
    /// A service's alert rules, in Consul.
    ObservabilityAlerts { service_id: Identifier },
    /// A service's scrape jobs, in Consul.
    ObservabilityMetricsScrapeJobs { service_id: Identifier },
    /// ant-data-silo's schemas in an environment and its databases' publications: one sync at a
    /// time, since ant-data-silo's own deploy syncs every database.
    AnalyticsSchema { environment: Identifier },
}

impl Display for DeploymentResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeploymentResource::HostService {
                host_id,
                service_id,
            } => write!(f, "host_service:{host_id}:{service_id}"),
            DeploymentResource::DatabaseMigration {
                service_id,
                environment,
            } => write!(f, "database_migration:{service_id}:{environment}"),
            DeploymentResource::GatewayRouting { environment } => {
                write!(f, "gateway_routing:{environment}")
            }
            DeploymentResource::RouteDns { environment } => {
                write!(f, "route_dns:{environment}")
            }
            DeploymentResource::ObservabilityLogMetrics {
                service_id,
                environment,
            } => write!(f, "observability_log_metrics:{service_id}:{environment}"),
            DeploymentResource::ObservabilityAlerts { service_id } => {
                write!(f, "observability_alerts:{service_id}")
            }
            DeploymentResource::ObservabilityMetricsScrapeJobs { service_id } => {
                write!(f, "observability_metrics_scrape_jobs:{service_id}")
            }
            DeploymentResource::AnalyticsSchema { environment } => {
                write!(f, "analytics_schema:{environment}")
            }
        }
    }
}

impl FromStr for DeploymentResource {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let parts: Vec<&str> = s.splitn(2, ':').collect();
        if parts.len() < 2 {
            anyhow::bail!("DeploymentResource missing type prefix: {s}");
        }

        let (variant, rest) = (parts[0], parts[1]);

        match variant {
            "host_service" => {
                let fields: Vec<&str> = rest.splitn(2, ':').collect();
                if fields.len() != 2 {
                    anyhow::bail!("host_service requires host_id:service_id, got: {rest}");
                }
                Ok(DeploymentResource::HostService {
                    host_id: Identifier::new(fields[0])?,
                    service_id: Identifier::new(fields[1])?,
                })
            }
            "database_migration" => {
                let fields: Vec<&str> = rest.splitn(2, ':').collect();
                if fields.len() != 2 {
                    anyhow::bail!(
                        "database_migration requires service_id:environment, got: {rest}"
                    );
                }
                Ok(DeploymentResource::DatabaseMigration {
                    service_id: Identifier::new(fields[0])?,
                    environment: Identifier::new(fields[1])?,
                })
            }
            "gateway_routing" => Ok(DeploymentResource::GatewayRouting {
                environment: Identifier::new(rest)?,
            }),
            "route_dns" => Ok(DeploymentResource::RouteDns {
                environment: Identifier::new(rest)?,
            }),
            "observability_log_metrics" => {
                let fields: Vec<&str> = rest.splitn(2, ':').collect();
                if fields.len() != 2 {
                    anyhow::bail!(
                        "observability_log_metrics requires service_id:environment, got: {rest}"
                    );
                }
                Ok(DeploymentResource::ObservabilityLogMetrics {
                    service_id: Identifier::new(fields[0])?,
                    environment: Identifier::new(fields[1])?,
                })
            }
            "observability_alerts" => Ok(DeploymentResource::ObservabilityAlerts {
                service_id: Identifier::new(rest)?,
            }),
            "observability_metrics_scrape_jobs" => {
                Ok(DeploymentResource::ObservabilityMetricsScrapeJobs {
                    service_id: Identifier::new(rest)?,
                })
            }
            "analytics_schema" => Ok(DeploymentResource::AnalyticsSchema {
                environment: Identifier::new(rest)?,
            }),
            _ => anyhow::bail!("Unknown DeploymentResource variant: {variant}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn id(s: &str) -> Identifier {
        Identifier::new(s).unwrap()
    }

    fn all_variants() -> Vec<DeploymentResource> {
        vec![
            DeploymentResource::HostService {
                host_id: id("antworker002"),
                service_id: id("ant-on-the-web"),
            },
            DeploymentResource::DatabaseMigration {
                service_id: id("ant-on-the-web-users-db"),
                environment: id("beta"),
            },
            DeploymentResource::GatewayRouting {
                environment: id("prod"),
            },
            DeploymentResource::RouteDns {
                environment: id("prod"),
            },
            DeploymentResource::ObservabilityLogMetrics {
                service_id: id("ant-on-the-web"),
                environment: id("beta"),
            },
            DeploymentResource::ObservabilityAlerts {
                service_id: id("ant-on-the-web"),
            },
            DeploymentResource::ObservabilityMetricsScrapeJobs {
                service_id: id("ant-on-the-web"),
            },
            DeploymentResource::AnalyticsSchema {
                environment: id("prod"),
            },
        ]
    }

    #[test]
    fn identifier_rejects_empty() {
        assert!(Identifier::new("").is_err());
    }

    #[test]
    fn identifier_rejects_colon() {
        assert!(Identifier::new("bad:value").is_err());
    }

    #[test]
    fn identifier_accepts_valid() {
        assert!(Identifier::new("ant-on-the-web").is_ok());
        assert!(Identifier::new("antworker002").is_ok());
        assert!(Identifier::new("prod").is_ok());
    }

    #[test]
    fn roundtrip_all_variants() {
        let keys = all_variants();

        for key in &keys {
            let s = key.to_string();
            let parsed: DeploymentResource = s.parse().unwrap();
            assert_eq!(&parsed, key, "Roundtrip failed for: {s}");
        }

        let unique: HashSet<_> = keys.iter().map(std::mem::discriminant).collect();
        assert_eq!(unique.len(), DeploymentResource::COUNT);
    }

    #[test]
    fn all_variants_produce_unique_strings() {
        let keys = all_variants();

        let strings: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
        let unique: HashSet<&String> = strings.iter().collect();
        assert_eq!(
            strings.len(),
            unique.len(),
            "Duplicate keys found: {:?}",
            strings
        );
    }

    #[test]
    fn same_variant_different_fields_unique() {
        let keys = [
            DeploymentResource::HostService {
                host_id: id("antworker001"),
                service_id: id("ant-on-the-web"),
            },
            DeploymentResource::HostService {
                host_id: id("antworker002"),
                service_id: id("ant-on-the-web"),
            },
            DeploymentResource::HostService {
                host_id: id("antworker001"),
                service_id: id("ant-gateway"),
            },
        ];

        let strings: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
        let unique: HashSet<&String> = strings.iter().collect();
        assert_eq!(
            strings.len(),
            unique.len(),
            "Duplicate keys found: {:?}",
            strings
        );
    }

    #[test]
    fn from_str_rejects_unknown_variant() {
        assert!("unknown:foo:bar".parse::<DeploymentResource>().is_err());
    }

    #[test]
    fn from_str_rejects_missing_fields() {
        assert!("host_service:only-one-field"
            .parse::<DeploymentResource>()
            .is_err());
        assert!("database_migration:only-one"
            .parse::<DeploymentResource>()
            .is_err());
        assert!("log_rules:only-one".parse::<DeploymentResource>().is_err());
    }

    #[test]
    fn from_str_rejects_empty_fields() {
        assert!("host_service::ant-on-the-web"
            .parse::<DeploymentResource>()
            .is_err());
        assert!("alert_rules:".parse::<DeploymentResource>().is_err());
    }

    #[test]
    fn serde_json_roundtrip() {
        for key in all_variants() {
            let json = serde_json::to_string(&key).unwrap();
            let parsed: DeploymentResource = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, key, "Serde roundtrip failed for: {json}");
        }
    }

    #[test]
    fn serde_json_rejects_colon_in_identifier() {
        let json = r#"{"type":"host_service","host_id":"bad:id","service_id":"ok"}"#;
        assert!(serde_json::from_str::<DeploymentResource>(json).is_err());
    }
}
