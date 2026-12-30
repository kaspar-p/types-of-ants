use tracing::info;

use crate::{
    event_loop::{
        analytics::sync_schema_step,
        deploy::{deploy_artifact, verify_deployment},
        migrate::migrate_step,
        observability::{push_alerts_step, push_log_metrics_step, push_metrics_scrape_jobs_step},
        replicate::{push_secrets_step, replicate_artifact_step},
        route_dns::push_route_dns_step,
        routes::push_routes_step,
    },
    pipeline::deployment_event::DeploymentEvent,
    pipeline_engine::engine::{Dispatch, DispatchDirection},
    state::AntZookeeperState,
};

/// The revision a step applies: a rollback restores the one
/// it goes back to, none if there's none.
fn routed_revision(d: &Dispatch) -> Option<&str> {
    match &d.direction {
        DispatchDirection::Deploy => Some(d.revision_id.as_str()),
        DispatchDirection::Unwind {
            restore_revision_id,
        } => restore_revision_id.as_deref(),
    }
}

/// The version of the project's artifact for the host's architecture that a host deployment puts
/// on the host: the revision's, or on an unwind the one it goes back to, none if there's none.
async fn deployed_version(
    state: &AntZookeeperState,
    d: &Dispatch,
    service_id: &str,
    host_id: &str,
) -> Result<Option<String>, anyhow::Error> {
    let Some(target_revision) = routed_revision(d) else {
        return Ok(None);
    };

    let (_, arch) = state
        .db
        .get_host(host_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("host not found: {host_id}"))?;

    let (_, version, _) = state
        .db
        .get_artifact_by_revision(target_revision, service_id, Some(&arch))
        .await?
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no artifact for revision={target_revision} service={service_id} arch={arch:?}"
            )
        })?;

    Ok(Some(version))
}

pub async fn dispatch(state: AntZookeeperState, d: Dispatch) -> Result<(), anyhow::Error> {
    let event: DeploymentEvent = serde_json::from_str(&d.node.event)?;

    match event {
        DeploymentEvent::ArtifactReplication {
            host_id,
            service_id,
            environment,
        } => match &d.direction {
            DispatchDirection::Deploy => {
                replicate_artifact_step(&state, &d.revision_id, &service_id, &environment, &host_id)
                    .await
            }
            DispatchDirection::Unwind { .. } => {
                info!(host_id = %host_id, service_id = %service_id, environment = %environment,
                        "ArtifactReplication unwind: no-op (artifacts are immutable)");
                Ok(())
            }
        },

        DeploymentEvent::SecretPush {
            host_id,
            service_id,
            environment,
        } => match &d.direction {
            DispatchDirection::Deploy => {
                push_secrets_step(&state, &d.revision_id, &service_id, &environment, &host_id).await
            }
            // The previous revision's secrets have the same names, a rollback keeps what's there.
            DispatchDirection::Unwind { .. } => Ok(()),
        },

        DeploymentEvent::HostDeployment {
            host_id,
            service_id,
            environment: _,
        } => match deployed_version(&state, &d, &service_id, &host_id).await? {
            Some(version) => deploy_artifact(&state, &service_id, &version, &host_id).await,
            None => {
                info!(host_id = %host_id, service_id = %service_id,
                    "HostDeployment unwind: no previous revision, stopping service");
                // TODO: implement service stop
                Ok(())
            }
        },

        DeploymentEvent::DeploymentVerification {
            host_id,
            service_id,
            environment: _,
        } => match deployed_version(&state, &d, &service_id, &host_id).await? {
            Some(version) => verify_deployment(&state, &service_id, &version, &host_id).await,
            // Nothing was deployed: an unwind without a revision to go back to.
            None => Ok(()),
        },

        DeploymentEvent::RouteProxyUpdate {
            service_id,
            environment,
        } => push_routes_step(&state, routed_revision(&d), &service_id, &environment).await,

        DeploymentEvent::RouteDnsUpdate {
            service_id,
            environment,
        } => push_route_dns_step(&state, routed_revision(&d), &service_id, &environment).await,

        DeploymentEvent::ObservabilityLogMetrics {
            service_id,
            environment,
        } => {
            push_log_metrics_step(
                &state,
                &d.revision_id,
                routed_revision(&d),
                &service_id,
                &environment,
            )
            .await
        }

        DeploymentEvent::ObservabilityAlerts {
            service_id,
            environment,
        } => {
            push_alerts_step(
                &state,
                &d.revision_id,
                routed_revision(&d),
                &service_id,
                &environment,
            )
            .await
        }

        DeploymentEvent::ObservabilityMetricsScrapeJobs {
            service_id,
            environment,
        } => {
            push_metrics_scrape_jobs_step(
                &state,
                &d.revision_id,
                routed_revision(&d),
                &service_id,
                &environment,
            )
            .await
        }

        DeploymentEvent::DatabaseMigration {
            service_id,
            environment,
        } => match &d.direction {
            DispatchDirection::Deploy => {
                migrate_step(&state, &d.revision_id, &service_id, &environment).await
            }
            // Migrations only go forward, a rollback runs the previous version against them.
            DispatchDirection::Unwind { .. } => Ok(()),
        },

        DeploymentEvent::AnalyticsSyncSchema {
            service_id,
            environment,
        } => match &d.direction {
            DispatchDirection::Deploy => sync_schema_step(&state, &service_id, &environment).await,
            // Like the migrations it follows, the silo's schema only grows.
            DispatchDirection::Unwind { .. } => Ok(()),
        },

        DeploymentEvent::EnvironmentGate { from, to } => {
            info!(from = %from, to = %to, "EnvironmentGate: pass-through");
            Ok(())
        }
    }
}
