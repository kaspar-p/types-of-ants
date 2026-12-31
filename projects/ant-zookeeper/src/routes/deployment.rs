use ant_library::routes::Routes;
use anyhow::Context;
use axum::{
    extract::{Path, State},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json,
};
use chrono::{DateTime, Utc};
use http::StatusCode;
use serde::{Deserialize, Serialize};
use tracing::info;

use crate::{
    err::AntZookeeperError,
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
        started_at: pipeline.started_at,
        finished_at: pipeline.finished_at,
    })
}

/// Every service in services.json, with its latest finished deployment and any in flight.
async fn list_deployments(
    State(state): State<AntZookeeperState>,
) -> Result<(StatusCode, Json<ListDeploymentsResponse>), AntZookeeperError> {
    let services_json = state.services.read()?;
    let mut service_ids = services_json.list_service_ids();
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

/// Stop a deployment that hasn't ended: its steps that didn't run never will. One that's unwinding
/// isn't stopped, halfway through a rollback the hosts would run different versions.
async fn cancel_deployment(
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
    if !matches!(pipeline.state.as_str(), "building" | "active" | "failed") {
        return Ok((
            StatusCode::CONFLICT,
            Json(AntZookeeperError::validation_msg(&format!(
                "{deployment_id} is {}, only a deployment that hasn't ended can be cancelled",
                pipeline.state
            ))),
        )
            .into_response());
    }

    state.engine.cancel(&deployment_id).await?;
    info!(
        "Cancelled deployment {deployment_id} of {}",
        pipeline.project_id
    );

    Ok(StatusCode::OK.into_response())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IteratePipelineResponse {}

async fn iterate_pipeline(
    State(state): State<AntZookeeperState>,
) -> Result<impl IntoResponse, AntZookeeperError> {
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

    Ok((StatusCode::OK, Json(IteratePipelineResponse {})))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryRequest {
    pub node_id: String,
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
    state
        .engine
        .retry(&req.node_id)
        .await
        .map_err(|e| AntZookeeperError::ValidationError(format!("{e:#}")))?;

    Ok((
        StatusCode::OK,
        Json(RetryResponse {
            retried_at: Utc::now(),
        }),
    ))
}

pub fn routes() -> Routes<AntZookeeperState> {
    Routes::new()
        .post("/iteration", post(iterate_pipeline))
        .post("/retry", post(retry_job))
        .get("/deployments", get(list_deployments))
        .get("/deployment/{deployment_id}", get(get_deployment))
        .post(
            "/deployment/{deployment_id}/cancel",
            post(cancel_deployment),
        )
}
