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
    RouteUpdate {
        environment: String,
    },
    AlertConfiguration {
        service_id: String,
        environment: String,
    },
    LogRuleConfiguration {
        host_id: String,
        service_id: String,
    },
    DatabaseMigration {
        service_id: String,
        environment: String,
    },
    EnvironmentGate {
        from: String,
        to: String,
    },
}
