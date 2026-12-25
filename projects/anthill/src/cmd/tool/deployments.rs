use ant_zookeeper::{
    client::{AntZookeeperClient, AntZookeeperClientConfig},
    routes::{
        deployment::{Deployment, GetDeploymentResponse, ListDeploymentsResponse},
        projects::{NodeState, ProjectDeploymentNode},
    },
};
use anyhow::Context;
use chrono::{DateTime, Utc};
use clap_complete::engine::ArgValueCompleter;

use crate::complete::complete_projects;

/// Deployments, as ant-zookeeper's API reports them: what each service runs, what's in flight,
/// and each step of one deployment.
#[derive(clap::Args)]
pub struct DeploymentsCmd {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Each service's latest finished version, and its deployments in flight or failed.
    List {
        /// Only these services, e.g. ant-archive ant-lumberjack.
        #[arg(add = ArgValueCompleter::new(complete_projects))]
        services: Vec<String>,
    },
    /// Each step of a deployment, on each host, with its error: a deployment's id, or a service's
    /// newest deployment in flight, else its latest finished one.
    Show {
        /// A deployment id, like pipe-dd12917ca7d7, or a service, like ant-lumberjack.
        #[arg(add = ArgValueCompleter::new(complete_projects))]
        deployment: String,
    },
    /// Runs a failed step again, by the node id `show` prints.
    Retry { node: String },
    /// Stops a deployment that hasn't ended. Its steps that didn't run never will.
    Cancel { deployment: String },
}

pub async fn deployments(cmd: DeploymentsCmd) -> Result<(), anyhow::Error> {
    // `ah deploy` reaches ant-zookeeper here too.
    let zookeeper = AntZookeeperClient::new(AntZookeeperClientConfig {
        tls: false,
        endpoint: "localhost:3235".to_string(),
    });

    match cmd.action {
        Action::List { services } => {
            for line in render_list(&zookeeper.list_deployments().await?, &services) {
                println!("{line}");
            }
        }
        Action::Show { deployment } => {
            let deployment_id = if deployment.starts_with("pipe-") {
                deployment
            } else {
                newest_deployment(&zookeeper.list_deployments().await?, &deployment)?
            };
            for line in render_deployment(&zookeeper.get_deployment(&deployment_id).await?) {
                println!("{line}");
            }
        }
        Action::Retry { node } => {
            let retried = zookeeper.retry(&node).await?;
            println!("Retried {node} at {}", retried.retried_at);
        }
        Action::Cancel { deployment } => {
            zookeeper.cancel_deployment(&deployment).await?;
            println!("Cancelled {deployment}");
        }
    }
    Ok(())
}

/// The service's newest deployment in flight, else its latest finished one.
fn newest_deployment(
    list: &ListDeploymentsResponse,
    service: &str,
) -> Result<String, anyhow::Error> {
    let deployments = list
        .services
        .iter()
        .find(|s| s.service_id == service)
        .with_context(|| format!("{service} isn't a service in services.json"))?;
    deployments
        .active
        .iter()
        .max_by_key(|d| d.started_at)
        .or(deployments.latest_finished.as_ref())
        .map(|d| d.deployment_id.clone())
        .with_context(|| format!("{service} was never deployed"))
}

fn time(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%d %H:%M").to_string()
}

fn version(d: &Deployment) -> &str {
    d.version.as_deref().unwrap_or("unbuilt")
}

/// One line per service: what it runs, then each deployment in flight or failed since.
fn render_list(list: &ListDeploymentsResponse, only: &[String]) -> Vec<String> {
    let rows = list
        .services
        .iter()
        .filter(|s| only.is_empty() || only.contains(&s.service_id))
        .map(|s| {
            let mut status = vec![s
                .latest_finished
                .as_ref()
                .map_or("none finished".to_string(), |d| version(d).to_string())];
            for d in &s.active {
                status.push(format!(
                    "{} {} {} since {}",
                    d.state,
                    version(d),
                    d.deployment_id,
                    time(d.started_at)
                ));
            }
            // A deployment that ended unfinished matters only until another one starts.
            if let (true, Some(d)) = (s.active.is_empty(), &s.last_attempt) {
                status.push(format!(
                    "{} {} {} at {}",
                    d.state,
                    version(d),
                    d.deployment_id,
                    time(d.finished_at.unwrap_or(d.started_at))
                ));
            }
            vec![s.service_id.clone(), status.join("  ")]
        })
        .collect();
    columns(rows)
}

/// The deployment, then one line per step in the order they run.
fn render_deployment(deployment: &GetDeploymentResponse) -> Vec<String> {
    let pipeline = &deployment.pipeline;
    let when = match pipeline.finished_at {
        Some(t) => format!("at {}", time(t)),
        None => format!("since {}", time(pipeline.started_at)),
    };
    let header = format!(
        "{} {} {} {}, {when}",
        deployment.service_id,
        deployment.version.as_deref().unwrap_or("unbuilt"),
        pipeline.pipeline_id,
        pipeline.state,
    );

    let rows = pipeline.layers.iter().flatten().map(step).collect();
    std::iter::once(header).chain(columns(rows)).collect()
}

/// A step's node id, what it does, where, its state and its error.
pub(crate) fn step(node: &ProjectDeploymentNode) -> Vec<String> {
    let field = |name: &str| node.event[name].as_str().unwrap_or_default().to_string();
    let place = match (node.event.get("from"), node.event.get("to")) {
        (Some(_), Some(_)) => format!("{} -> {}", field("from"), field("to")),
        _ => field("environment"),
    };
    let (state, error) = match &node.state {
        NodeState::Pending => ("pending", None),
        NodeState::Executable => ("executable", None),
        NodeState::InProgress => ("in_progress", None),
        NodeState::Finished => ("finished", None),
        NodeState::Failed { error } => ("failed", error.as_deref()),
        NodeState::Cancelled => ("cancelled", None),
        NodeState::Unwound { error } => ("unwound", error.as_deref()),
        NodeState::UnwindFailed { error } => ("unwind_failed", error.as_deref()),
    };
    vec![
        node.node_id.clone(),
        field("type"),
        place,
        field("host_id"),
        state.to_string(),
        error.unwrap_or_default().to_string(),
    ]
}

/// Rows with every column but the last padded to its widest cell.
pub(super) fn columns(rows: Vec<Vec<String>>) -> Vec<String> {
    let mut widths: Vec<usize> = vec![];
    for row in &rows {
        for (i, cell) in row.iter().enumerate().take(row.len().saturating_sub(1)) {
            match widths.get_mut(i) {
                Some(w) => *w = (*w).max(cell.len()),
                None => widths.push(cell.len()),
            }
        }
    }
    rows.into_iter()
        .map(|row| {
            let last = row.len().saturating_sub(1);
            row.iter()
                .enumerate()
                .map(|(i, cell)| match i == last {
                    true => cell.clone(),
                    false => format!("{cell:<width$}", width = widths[i]),
                })
                .collect::<Vec<_>>()
                .join("  ")
                .trim_end()
                .to_string()
        })
        .collect()
}

#[cfg(test)]
mod test {
    use ant_zookeeper::routes::deployment::{GetDeploymentResponse, ListDeploymentsResponse};
    use serde_json::json;

    use super::{newest_deployment, render_deployment, render_list};

    fn deployment(id: &str, version: &str, state: &str) -> serde_json::Value {
        json!({
            "deploymentId": id,
            "revisionId": "rev-1",
            "version": version,
            "state": state,
            "startedAt": "2026-12-07T02:33:11Z",
            "finishedAt": null,
        })
    }

    fn list() -> ListDeploymentsResponse {
        serde_json::from_value(json!({ "services": [
            {
                "serviceId": "ant-archive",
                "latestFinished": deployment("pipe-a", "717-x", "finished"),
                "lastAttempt": null,
                "active": [],
            },
            {
                "serviceId": "ant-lumberjack",
                "latestFinished": deployment("pipe-l1", "700-x", "finished"),
                "lastAttempt": deployment("pipe-l2", "718-x", "superseded"),
                "active": [deployment("pipe-l3", "720-x", "failed")],
            },
            {
                "serviceId": "ant-new",
                "latestFinished": null,
                "lastAttempt": null,
                "active": [],
            },
        ]}))
        .unwrap()
    }

    #[test]
    fn render_list_names_what_each_service_runs_and_whats_in_flight() {
        assert_eq!(
            render_list(&list(), &[]),
            vec![
                "ant-archive     717-x",
                "ant-lumberjack  700-x  failed 720-x pipe-l3 since 2026-12-07 02:33",
                "ant-new         none finished",
            ]
        );
    }

    #[test]
    fn render_list_shows_only_the_services_asked_for() {
        assert_eq!(
            render_list(&list(), &["ant-archive".to_string()]),
            vec!["ant-archive  717-x"]
        );
    }

    #[test]
    fn newest_deployment_is_the_one_in_flight() {
        assert_eq!(
            newest_deployment(&list(), "ant-lumberjack").unwrap(),
            "pipe-l3"
        );
    }

    #[test]
    fn newest_deployment_is_the_finished_one_with_none_in_flight() {
        assert_eq!(newest_deployment(&list(), "ant-archive").unwrap(), "pipe-a");
    }

    #[test]
    fn newest_deployment_of_an_undeployed_service_is_none() {
        assert!(newest_deployment(&list(), "ant-new").is_err());
        assert!(newest_deployment(&list(), "ant-nothing").is_err());
    }

    fn node(id: &str, event: serde_json::Value, state: serde_json::Value) -> serde_json::Value {
        json!({ "nodeId": id, "event": event, "state": state, "resourceKey": null, "events": [] })
    }

    #[test]
    fn render_deployment_lists_each_step_with_its_host_and_error() {
        let deployment: GetDeploymentResponse = serde_json::from_value(json!({
            "serviceId": "ant-lumberjack",
            "version": "720-x",
            "artifacts": [],
            "pipeline": {
                "pipelineId": "pipe-l3",
                "revisionId": "rev-1",
                "state": "failed",
                "startedAt": "2026-12-07T02:33:11Z",
                "finishedAt": null,
                "timeline": [],
                "layers": [
                    [
                        node(
                            "node-1",
                            json!({"type": "artifact_replication", "host_id": "antworker001", "service_id": "ant-lumberjack", "environment": "prod"}),
                            json!({"state": "finished"}),
                        ),
                        node(
                            "node-2",
                            json!({"type": "artifact_replication", "host_id": "antworker008", "service_id": "ant-lumberjack", "environment": "prod"}),
                            json!({"state": "failed", "error": "task panic: host exists"}),
                        ),
                    ],
                    [node(
                        "node-3",
                        json!({"type": "environment_gate", "from": "beta", "to": "prod"}),
                        json!({"state": "pending"}),
                    )],
                ],
            },
        }))
        .unwrap();

        assert_eq!(
            render_deployment(&deployment),
            vec![
                "ant-lumberjack 720-x pipe-l3 failed, since 2026-12-07 02:33",
                "node-1  artifact_replication  prod          antworker001  finished",
                "node-2  artifact_replication  prod          antworker008  failed    task panic: host exists",
                "node-3  environment_gate      beta -> prod                pending",
            ]
        );
    }
}
