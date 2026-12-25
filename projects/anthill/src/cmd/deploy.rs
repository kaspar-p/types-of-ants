use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
    time::Duration,
};

use ant_library::services::Services;
use ant_zookeeper::{
    client::{AntZookeeperClient, AntZookeeperClientConfig},
    routes::{
        deployment::ListDeploymentsResponse, projects::ProjectDeploymentPipeline,
        service::UpsertRevisionRequest,
    },
};
use clap_complete::ArgValueCompleter;
use tracing::{info, warn};

use crate::{
    cmd::{build::BuildCmd, tool::deployments::step},
    complete::complete_projects,
};

#[derive(Clone, clap::Args)]
pub struct DeployCmd {
    /// The projects to deploy, one after another.
    #[arg(
        add = ArgValueCompleter::new(complete_projects),
        required_unless_present = "all",
        conflicts_with = "all"
    )]
    projects: Vec<String>,

    /// Deploy every project in services.json. Leaves out ant-matchmaker, whose restart would break
    /// the other deployments.
    #[arg(long)]
    all: bool,

    /// Wait for each deployment to end, printing its steps as they change: exit 0 once every one
    /// finishes, 1 once any fails, so `ah deploy --block a b && ah deploy --block c` is a chain.
    /// Several projects deploy at once.
    #[arg(long)]
    block: bool,
}

/// How often --block asks ant-zookeeper about the deployment.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// How a deployment ended, by its pipeline's state: none while it's still running, building,
/// active or unwinding a failure.
fn outcome(pipeline_state: &str) -> Option<Result<(), ()>> {
    match pipeline_state {
        "finished" => Some(Ok(())),
        "failed" | "superseded" | "cancelled" | "unwound" | "unwind_failed" => Some(Err(())),
        _ => None,
    }
}

/// The pipeline's step changes after the first `seen`, one line each: when, the step, where, and
/// the state it reached, with its error once it failed.
fn transitions(pipeline: &ProjectDeploymentPipeline, seen: usize) -> Vec<String> {
    let steps: HashMap<&str, Vec<String>> = pipeline
        .layers
        .iter()
        .flatten()
        .map(|node| (node.node_id.as_str(), step(node)))
        .collect();
    pipeline
        .timeline
        .iter()
        .skip(seen)
        .map(|entry| {
            // step's cells: node id, type, place, host, state, error.
            let cells = steps.get(entry.node_id.as_str());
            let cell = |i: usize| cells.map(|c| c[i].as_str()).unwrap_or_default();
            let error = match entry.to_state.as_str() {
                "failed" | "unwind_failed" => cell(5),
                _ => "",
            };
            [
                entry.created_at.format("%H:%M:%S").to_string().as_str(),
                cell(1),
                cell(2),
                cell(3),
                entry.to_state.as_str(),
                error,
            ]
            .into_iter()
            .filter(|c| !c.is_empty())
            .collect::<Vec<_>>()
            .join("  ")
        })
        .collect()
}

/// The deployment of `revision`, once ant-zookeeper has made it.
fn deployment_of(list: &ListDeploymentsResponse, project: &str, revision: &str) -> Option<String> {
    let service = list.services.iter().find(|s| s.service_id == project)?;
    service
        .active
        .iter()
        .chain(&service.last_attempt)
        .chain(&service.latest_finished)
        .find(|d| d.revision_id == revision)
        .map(|d| d.deployment_id.clone())
}

/// Follow `project`'s deployment of `revision` until it ends, printing each step as it changes.
async fn block(
    client: &AntZookeeperClient,
    project: &str,
    revision: &str,
) -> Result<(), anyhow::Error> {
    // ant-zookeeper restarting, which it does on the laptop, doesn't end the deployment: its
    // pipeline goes on once it's back, so a failed request is asked again.
    let deployment_id = loop {
        match client.list_deployments().await {
            Ok(list) => {
                if let Some(id) = deployment_of(&list, project, revision) {
                    break id;
                }
            }
            Err(e) => warn!("Asking again for {project}'s deployment: {e:#}"),
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    };
    info!("Following {project}'s deployment {deployment_id}");

    let mut seen = 0;
    loop {
        let pipeline = match client.get_deployment(&deployment_id).await {
            Ok(deployment) => deployment.pipeline,
            Err(e) => {
                warn!("Asking again for {deployment_id}: {e:#}");
                tokio::time::sleep(POLL_INTERVAL).await;
                continue;
            }
        };
        for line in transitions(&pipeline, seen) {
            println!("{project}  {line}");
        }
        seen = pipeline.timeline.len();
        match outcome(&pipeline.state) {
            Some(Ok(())) => {
                println!("{project} {deployment_id} finished");
                return Ok(());
            }
            Some(Err(())) => {
                anyhow::bail!(
                    "{project} {deployment_id} {}: `ah tool deployments show {deployment_id}`",
                    pipeline.state
                )
            }
            None => tokio::time::sleep(POLL_INTERVAL).await,
        }
    }
}

/// Deployed on their own, because their restarts break every other deployment in flight:
/// ant-matchmaker takes Consul down while services register with it.
const DEPLOYED_ALONE: [&str; 1] = ["ant-matchmaker"];

/// The projects `--all` deploys: those running on a host that takes deployments, with a
/// `projects/{project}/anthill.json` to build from. Sorted.
fn deployable_projects(services: &Services, projects_dir: &Path) -> Vec<String> {
    services
        .hosts()
        .flat_map(|(_, host)| host.services.iter().map(|s| s.project.as_str()))
        .filter(|project| !DEPLOYED_ALONE.contains(project))
        .filter(|project| projects_dir.join(project).join("anthill.json").exists())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(str::to_string)
        .collect()
}

pub async fn deploy(cmd: DeployCmd) -> () {
    let projects = if cmd.all {
        let repo = git2::Repository::discover(".").expect("not in the types-of-ants repository");
        let root = repo.workdir().expect("repository has no working directory");
        let services =
            Services::from_path(&root.join("services.json")).expect("read services.json");
        let projects = deployable_projects(&services, &root.join("projects"));
        info!(
            "Deploying all {} projects. Deploy {} on their own.",
            projects.len(),
            DEPLOYED_ALONE.join(" and ")
        );
        projects
    } else {
        cmd.projects
    };

    match projects.as_slice() {
        [project] => {
            let revision = deploy_project(project.clone()).await;
            if cmd.block {
                let client = zookeeper();
                if let Err(e) = block(&client, project, &revision).await {
                    eprintln!("{e:#}");
                    std::process::exit(1);
                }
            }
        }
        _ => deploy_each(&projects, cmd.block),
    }
}

fn zookeeper() -> AntZookeeperClient {
    AntZookeeperClient::new(AntZookeeperClientConfig {
        tls: false,
        endpoint: "localhost:3235".to_string(),
    })
}

/// Runs `ah deploy <project>` for each project in its own process, so one failing build doesn't
/// stop the rest, then reports what failed. With `block`, they all run at once, each waiting for
/// its deployment to end.
fn deploy_each(projects: &[String], block: bool) {
    let ah = std::env::current_exe().expect("path of ah");

    info!("Deploying {}", projects.join(", "));

    let mut failed = vec![];
    if block {
        let children: Vec<_> = projects
            .iter()
            .map(|project| {
                info!("ah deploy {project} --block");
                let child = std::process::Command::new(&ah)
                    .args(["deploy", project, "--block"])
                    .spawn();
                (project, child)
            })
            .collect();
        for (project, child) in children {
            if !matches!(child.and_then(|mut c| c.wait()), Ok(s) if s.success()) {
                failed.push(project.clone());
            }
        }
    } else {
        for project in projects {
            info!("ah deploy {project}");
            let status = std::process::Command::new(&ah)
                .args(["deploy", project])
                .status();
            if !matches!(status, Ok(s) if s.success()) {
                failed.push(project.clone());
            }
        }
    }

    if failed.is_empty() {
        info!("Deployed all {} projects.", projects.len());
    } else {
        eprintln!(
            "{} of {} failed to deploy: {}",
            failed.len(),
            projects.len(),
            failed.join(", ")
        );
        std::process::exit(1);
    }
}

/// Build `project` and register its artifacts, which starts its deployment: the revision's id.
async fn deploy_project(project: String) -> String {
    let client = zookeeper();

    let revision = client
        .upsert_revision(UpsertRevisionRequest {
            project: project.clone(),
        })
        .await
        .unwrap();

    let files = crate::cmd::build::build(BuildCmd::new(project.clone(), None, false)).await;

    let handles = files
        .into_iter()
        .map(|f| {
            let project = project.clone();
            let rev2 = revision.revision.clone();
            tokio::task::spawn_blocking(|| async move {
                info!("... registering artifact");
                let client = zookeeper();
                client
                    .register_artifact(&rev2, &project, &f.arch, &f.version, &f.file.file_path())
                    .await
                    .expect("register artifact");

                f.file.close().expect("failed to close deployment file");

                info!("... artifact registered.");
            })
        })
        .collect::<Vec<_>>();

    let handles = futures::future::join_all(handles)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("task scheduling failed");

    futures::future::join_all(handles).await;

    revision.revision
}

#[cfg(test)]
mod test {
    use ant_library::services::Services;
    use tempfile::TempDir;

    use ant_zookeeper::routes::{
        deployment::ListDeploymentsResponse, projects::ProjectDeploymentPipeline,
    };
    use serde_json::json;

    use super::{deployable_projects, deployment_of, outcome, transitions};

    #[test]
    fn outcome_waits_for_a_deployment_still_running() {
        for state in ["building", "active", "unwinding"] {
            assert_eq!(outcome(state), None, "{state}");
        }
    }

    #[test]
    fn outcome_is_success_only_when_finished() {
        assert_eq!(outcome("finished"), Some(Ok(())));
        for state in [
            "failed",
            "superseded",
            "cancelled",
            "unwound",
            "unwind_failed",
        ] {
            assert_eq!(outcome(state), Some(Err(())), "{state}");
        }
    }

    fn pipeline() -> ProjectDeploymentPipeline {
        let node = |id: &str, event: serde_json::Value, state: serde_json::Value| json!({ "nodeId": id, "event": event, "state": state, "resourceKey": null, "events": [] });
        serde_json::from_value(json!({
            "pipelineId": "pipe-1",
            "revisionId": "rev-1",
            "state": "failed",
            "startedAt": "2026-12-24T20:00:00Z",
            "finishedAt": null,
            "layers": [[
                node(
                    "node-1",
                    json!({"type": "artifact_replication", "host_id": "antworker002", "environment": "beta"}),
                    json!({"state": "finished"}),
                ),
                node(
                    "node-2",
                    json!({"type": "database_migration", "environment": "beta"}),
                    json!({"state": "failed", "error": "relation \"verification\" does not exist"}),
                ),
            ]],
            "timeline": [
                {"nodeId": "node-1", "toState": "in_progress", "reason": "job", "createdAt": "2026-12-24T20:00:01Z"},
                {"nodeId": "node-1", "toState": "finished", "reason": "job", "createdAt": "2026-12-24T20:00:05Z"},
                {"nodeId": "node-2", "toState": "failed", "reason": "fail job=j", "createdAt": "2026-12-24T20:00:09Z"},
            ],
        }))
        .unwrap()
    }

    #[test]
    fn transitions_print_each_step_change_once_with_its_error() {
        assert_eq!(
            transitions(&pipeline(), 0),
            vec![
                "20:00:01  artifact_replication  beta  antworker002  in_progress",
                "20:00:05  artifact_replication  beta  antworker002  finished",
                "20:00:09  database_migration  beta  failed  relation \"verification\" does not exist",
            ]
        );
        assert_eq!(
            transitions(&pipeline(), 2),
            vec!["20:00:09  database_migration  beta  failed  relation \"verification\" does not exist"]
        );
        assert!(transitions(&pipeline(), 3).is_empty());
    }

    #[test]
    fn deployment_of_finds_the_revisions_deployment_once_made() {
        let deployment = |id: &str, revision: &str| {
            json!({
                "deploymentId": id, "revisionId": revision, "version": "1-x", "state": "active",
                "startedAt": "2026-12-24T20:00:00Z", "finishedAt": null,
            })
        };
        let list: ListDeploymentsResponse = serde_json::from_value(json!({ "services": [{
            "serviceId": "ant-data-farm",
            "latestFinished": deployment("pipe-old", "rev-old"),
            "lastAttempt": null,
            "active": [deployment("pipe-new", "rev-new")],
        }]}))
        .unwrap();

        assert_eq!(
            deployment_of(&list, "ant-data-farm", "rev-new").as_deref(),
            Some("pipe-new")
        );
        assert_eq!(deployment_of(&list, "ant-data-farm", "rev-next"), None);
        assert_eq!(deployment_of(&list, "ant-archive", "rev-new"), None);
    }

    #[test]
    fn deployable_projects_are_services_with_a_manifest() {
        let projects_dir = TempDir::new().unwrap();
        for project in [
            "ant-on-the-web",
            "ant-data-farm",
            "ant-host-agent",
            "ant-matchmaker",
            "ant-library",
        ] {
            let dir = projects_dir.path().join(project);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("anthill.json"), "{}").unwrap();
        }
        // In services.json without a project of its own, like nextcloud-webdav.
        std::fs::create_dir_all(projects_dir.path().join("ant-sawmill")).unwrap();

        let services: Services = serde_json::from_value(serde_json::json!({
            "hosts": {
                "antworker001": {
                    "auto_deployable": true,
                    "architecture": "aarch64",
                    "services": [
                        { "env": "prod", "project": "ant-on-the-web" },
                        { "env": "prod", "project": "ant-host-agent" },
                        { "env": "prod", "project": "ant-matchmaker" },
                        { "env": "prod", "project": "ant-sawmill" }
                    ]
                },
                "antworker002": {
                    "auto_deployable": true,
                    "architecture": "aarch64",
                    "services": [
                        { "env": "beta", "project": "ant-on-the-web" },
                        { "env": "beta", "project": "ant-data-farm" }
                    ]
                },
                "greg01": {
                    "auto_deployable": false,
                    "architecture": "x86_64",
                    "services": [{ "env": "prod", "project": "ant-archive-storage" }]
                }
            }
        }))
        .unwrap();

        assert_eq!(
            deployable_projects(&services, projects_dir.path()),
            vec![
                "ant-data-farm".to_string(),
                "ant-host-agent".to_string(),
                "ant-on-the-web".to_string()
            ]
        );
    }
}
