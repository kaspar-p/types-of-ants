use ant_library::routes::Routes;
use anyhow::Context;
use axum::{
    extract::{Path, State},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json,
};
use chrono::{DateTime, Utc};
use futures::future::join_all;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use tracing::{error, info, info_span, Instrument};

use crate::{
    err::AntZookeeperError,
    event_loop::{
        drive_revisions,
        perform::JobCompletion,
        transition::{self, DeploymentEvent},
    },
    pipeline::dispatch::dispatch,
    pipeline_engine::engine::Pipeline,
    routes::projects::{pipeline_to_view, ProjectDeploymentPipeline},
    state::AntZookeeperState,
};

/// One deployment (a pipeline run for one revision), without its nodes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deployment {
    pub deployment_id: String,
    pub revision_id: String,
    /// The build version of the revision's artifacts, e.g. "465-2025-11-08-19-12-d19a982".
    pub version: Option<String>,
    pub state: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceDeployments {
    pub service_id: String,
    pub latest_finished: Option<Deployment>,
    /// The latest deployment since `latest_finished` that ended without finishing.
    pub last_attempt: Option<Deployment>,
    /// Deployments still running, or failed and waiting for a retry or a newer revision.
    pub active: Vec<Deployment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListDeploymentsResponse {
    pub services: Vec<ServiceDeployments>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeploymentArtifact {
    pub architecture: String,
    pub build_version: String,
    pub size_bytes: i64,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetDeploymentResponse {
    pub service_id: String,
    pub version: Option<String>,
    pub artifacts: Vec<DeploymentArtifact>,
    pub pipeline: ProjectDeploymentPipeline,
}

async fn artifacts(
    state: &AntZookeeperState,
    revision_id: &str,
) -> Result<Vec<DeploymentArtifact>, anyhow::Error> {
    Ok(state
        .db
        .list_artifacts_for_revision_id(revision_id)
        .await?
        .into_iter()
        .map(
            |(_, _, arch, build_version, size_bytes, fingerprint)| DeploymentArtifact {
                architecture: arch.to_string(),
                build_version,
                size_bytes,
                fingerprint,
            },
        )
        .collect())
}

/// Activation requires every artifact of a revision to share one version, so any artifact's
/// version is the revision's version.
fn version(artifacts: &[DeploymentArtifact]) -> Option<String> {
    artifacts.first().map(|a| a.build_version.clone())
}

async fn to_deployment(
    state: &AntZookeeperState,
    pipeline: Pipeline,
) -> Result<Deployment, anyhow::Error> {
    let version = version(&artifacts(state, &pipeline.revision_id).await?);

    Ok(Deployment {
        deployment_id: pipeline.pipeline_id,
        revision_id: pipeline.revision_id,
        version,
        state: pipeline.state,
        started_at: pipeline.created_at,
        finished_at: pipeline.finished_at,
    })
}

/// Every service in services.json, with its latest finished deployment and any in flight.
async fn list_deployments(
    State(state): State<AntZookeeperState>,
) -> Result<(StatusCode, Json<ListDeploymentsResponse>), AntZookeeperError> {
    let mut service_ids = state.services.list_service_ids();
    service_ids.sort();

    let mut services = vec![];
    for service_id in service_ids {
        let latest_finished = match state.engine.latest_finished_pipeline(service_id).await? {
            Some(p) => Some(to_deployment(&state, p).await?),
            None => None,
        };

        let last_attempt = match state.engine.latest_failed_attempt(service_id).await? {
            Some(p) => Some(to_deployment(&state, p).await?),
            None => None,
        };

        let mut active = vec![];
        for p in state.engine.active_pipelines(service_id).await? {
            active.push(to_deployment(&state, p).await?);
        }

        services.push(ServiceDeployments {
            service_id: service_id.to_string(),
            latest_finished,
            last_attempt,
            active,
        });
    }

    Ok((StatusCode::OK, Json(ListDeploymentsResponse { services })))
}

async fn get_deployment(
    State(state): State<AntZookeeperState>,
    Path(deployment_id): Path<String>,
) -> Result<Response, AntZookeeperError> {
    let Some(pipeline) = state.engine.pipeline(&deployment_id).await? else {
        return Ok((
            StatusCode::NOT_FOUND,
            Json(AntZookeeperError::ResourceNotFound(deployment_id)),
        )
            .into_response());
    };

    let service_id = pipeline.project_id.clone();
    let artifacts = artifacts(&state, &pipeline.revision_id).await?;

    Ok((
        StatusCode::OK,
        Json(GetDeploymentResponse {
            service_id,
            version: version(&artifacts),
            artifacts,
            pipeline: pipeline_to_view(&state.engine, pipeline).await?,
        }),
    )
        .into_response())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IteratePipelineResponse {}

async fn iterate_pipeline(
    State(state): State<AntZookeeperState>,
) -> Result<impl IntoResponse, AntZookeeperError> {
    // New pipeline engine tick
    let state_for_dispatch = state.clone();
    let tick_handle = state
        .engine
        .tick(move |d| {
            let state = state_for_dispatch.clone();
            async move { dispatch(state, d).await }
        })
        .await
        .with_context(|| "Pipeline engine tick failure")?;
    tick_handle
        .join()
        .await
        .with_context(|| "Pipeline engine join failure")?;

    // Legacy: Schedule any deployment jobs available
    drive_revisions(&state.db, 1)
        .await
        .with_context(|| "Pipeline orchestration failure")?;

    let unfinished_jobs = state.db.list_unfinished_deployment_jobs().await?;

    if unfinished_jobs.len() > 0 {
        info!("Processing {} unfinished jobs...", unfinished_jobs.len());
    }

    let handles = unfinished_jobs.into_iter().map(|job| {
        let state = state.clone();
        async move {
            let event = DeploymentEvent(job.revision.clone(), job.event_document.clone().into());

            let perform_fn = transition::transition(&state.db, &event).await?.perform;

            let is_success = match perform_fn {
                None => {
                    error!(
                        "ANT-ERR-081: Deployment job rev={} event={} has no perform, but ignoring...",
                        event.0,
                        event.1.to_string()
                    );

                    // Just marking it complete, shouldn't have happened though
                    Some(true)
                }

                Some(perform_fn) => {
                    // Do the work.

                    state.db.start_deployment_job(&job.job_id).await?;

                    let work: Result<
                        Result<JobCompletion<()>, anyhow::Error>,
                        tokio::task::JoinError,
                    > = tokio::spawn({
                        let job_id = job.job_id.clone();
                        let state = state.clone();
                        let event2 = event.clone();
                        let event3 = event.clone();
                        let span = info_span!("job", job_id = job_id);
                        async move {
                            perform_fn(&state, event2).await.with_context(|| {
                                format!(
                                    "Failed to perform scheduled deployment job [{}] for event \
                                     [{}]",
                                    job_id, event3
                                )
                            })
                        }
                        .instrument(span)
                    })
                    .await;

                    let is_success: Option<bool> = match &work {
                        Ok(Ok(JobCompletion::Pending)) => None,
                        Ok(Ok(JobCompletion::Finished(_))) => {
                            info!("Completed [{}] for {event}", job.job_id);
                            Some(true)
                        }
                        Ok(Err(e)) => {
                            error!("ANT-ERR-082: Handler Error: {:?}", e);
                            Some(false)
                        }
                        Err(e) => {
                            error!("ANT-ERR-083: Orchestration Error: {:?}", e);
                            Some(false)
                        }
                    };

                    is_success
                }
            };

            // If the job finished, set its status and finished_at timestamp.
            if let Some(is_success) = is_success {
                state
                    .db
                    .complete_deployment_job(
                        &job.job_id,
                        &job.revision,
                        &job.event_document,
                        is_success,
                    )
                    .await?;
            } else {
                // Clear the started_at field to set the job back to pending.
                state.db.unstart_deployment_job(&job.job_id).await?;
            }

            return Ok(());
        }
    });

    join_all(handles)
        .await
        .into_iter()
        .collect::<Result<(), anyhow::Error>>()?;

    Ok((StatusCode::OK, Json(IteratePipelineResponse {})))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryRequest {
    pub job_id: Option<String>,
    pub node_id: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryResponse {
    pub retried_at: DateTime<Utc>,
}

async fn retry_job(
    State(state): State<AntZookeeperState>,
    Json(req): Json<RetryRequest>,
) -> Result<impl IntoResponse, AntZookeeperError> {
    // New pipeline engine: retry by node_id
    if let Some(node_id) = &req.node_id {
        state
            .engine
            .retry(node_id)
            .await
            .map_err(|e| AntZookeeperError::ValidationError(e.to_string()))?;
        return Ok((
            StatusCode::OK,
            Json(RetryResponse {
                retried_at: Utc::now(),
            }),
        ));
    }

    // Legacy system: retry by job_id
    let job_id = req.job_id.as_deref().ok_or_else(|| {
        AntZookeeperError::ValidationError("either jobId or nodeId is required".to_string())
    })?;

    match state.db.get_deployment_job(job_id).await? {
        None => {
            return Err(AntZookeeperError::ResourceNotFound(job_id.to_string()));
        }
        Some((_, is_success, is_retryable, updated_at, _, _)) => {
            if is_success {
                return Err(AntZookeeperError::ValidationError(format!(
                    "Job {} has already been completed and cannot be retried.",
                    job_id
                )));
            }

            if is_retryable {
                return Ok((
                    StatusCode::OK,
                    Json(RetryResponse {
                        retried_at: updated_at,
                    }),
                ));
            }
        }
    }

    let updated_at = state.db.set_deployment_job_retryable(job_id, true).await?;

    Ok((
        StatusCode::OK,
        Json(RetryResponse {
            retried_at: updated_at,
        }),
    ))
}

pub fn routes() -> Routes<AntZookeeperState> {
    Routes::new()
        .post("/iteration", post(iterate_pipeline))
        .post("/retry", post(retry_job))
        .get("/deployments", get(list_deployments))
        .get("/deployment/{deployment_id}", get(get_deployment))
}
