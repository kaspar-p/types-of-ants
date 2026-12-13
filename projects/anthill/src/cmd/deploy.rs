use std::{collections::BTreeSet, path::Path};

use ant_library::services::Services;
use ant_zookeeper::{client::AntZookeeperClientConfig, routes::service::UpsertRevisionRequest};
use clap_complete::ArgValueCompleter;
use tracing::info;

use crate::{cmd::build::BuildCmd, complete::complete_projects};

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
}

/// Deployed on their own, because their restarts break every other deployment in flight:
/// ant-matchmaker takes Consul down while services register with it.
const DEPLOYED_ALONE: [&str; 1] = ["ant-matchmaker"];

/// The projects `--all` deploys: those running on a host that takes deployments, with a
/// `projects/{project}/anthill.json` to build from. Sorted.
fn deployable_projects(services: &Services, projects_dir: &Path) -> Vec<String> {
    services
        .hosts
        .values()
        .filter(|host| !host.ineligible_for_deployments())
        .flat_map(|host| host.services.iter().map(|s| s.project.as_str()))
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
        [project] => deploy_project(project.clone()).await,
        _ => deploy_each(&projects),
    }
}

/// Runs `ah deploy <project>` for each project in its own process, so one failing build doesn't
/// stop the rest, then reports what failed.
fn deploy_each(projects: &[String]) {
    let ah = std::env::current_exe().expect("path of ah");

    info!("Deploying {}", projects.join(", "));

    let mut failed = vec![];
    for project in projects {
        info!("ah deploy {project}");
        let status = std::process::Command::new(&ah)
            .args(["deploy", project])
            .status();
        if !matches!(status, Ok(s) if s.success()) {
            failed.push(project.clone());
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

async fn deploy_project(project: String) -> () {
    let client = ant_zookeeper::client::AntZookeeperClient::new(AntZookeeperClientConfig {
        tls: false,
        endpoint: "localhost:3235".to_string(),
    });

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
                let client =
                    ant_zookeeper::client::AntZookeeperClient::new(AntZookeeperClientConfig {
                        tls: false,
                        endpoint: "localhost:3235".to_string(),
                    });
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

    ()
}

#[cfg(test)]
mod test {
    use ant_library::services::Services;
    use tempfile::TempDir;

    use super::deployable_projects;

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
