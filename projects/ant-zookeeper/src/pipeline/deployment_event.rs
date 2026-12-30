use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DeploymentEvent {
    ArtifactReplication {
        host_id: String,
        service_id: String,
        environment: String,
    },
    /// Write the revision's manifest secrets to the host, before the unit restarts and loads them.
    SecretPush {
        host_id: String,
        service_id: String,
        environment: String,
    },
    HostDeployment {
        host_id: String,
        service_id: String,
        environment: String,
    },
    DeploymentVerification {
        host_id: String,
        service_id: String,
        environment: String,
    },
    /// Send the project's anthill.json routes in the environment to the gateway's ant-gateway-config.
    RouteProxyUpdate {
        service_id: String,
        environment: String,
    },
    /// Point the project's route domains at the gateway in DNS.
    RouteDnsUpdate {
        service_id: String,
        environment: String,
    },
    /// Put the project's anthill.json `observability.log_metrics` in Consul, where every host's
    /// ant-lumberjack reads it.
    ObservabilityLogMetrics {
        service_id: String,
        environment: String,
    },
    /// Put the project's anthill.json `observability.alerts` in Consul, where ant-monitor reads
    /// it. Prod only.
    ObservabilityAlerts {
        service_id: String,
        environment: String,
    },
    /// Put the project's anthill.json `observability.metrics_scrape_jobs` in Consul, where
    /// ant-monitor reads it. Prod only.
    ObservabilityMetricsScrapeJobs {
        service_id: String,
        environment: String,
    },
    DatabaseMigration {
        service_id: String,
        environment: String,
    },
    /// Make the database stream to ant-data-silo and give the silo its schema as the migrations
    /// left it, see event_loop::analytics. ant-data-silo's own does it for every database.
    AnalyticsSyncSchema {
        service_id: String,
        environment: String,
    },
    EnvironmentGate {
        from: String,
        to: String,
    },
}
