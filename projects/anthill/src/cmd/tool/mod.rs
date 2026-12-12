//! Tools for operating the typesofants fleet: its logs, its metrics, its dashboards and its
//! deployments.

pub mod ant_monitor;
pub mod cluster;
pub mod deployments;
pub mod logs;
pub mod metrics;
mod series;
mod window;

use anthill_manifest::AnthillManifest;
use anyhow::Context;

use crate::git::GitState;

#[derive(clap::Args)]
pub struct ToolCmd {
    #[command(subcommand)]
    tool: Tool,
}

#[derive(clap::Subcommand)]
enum Tool {
    Logs(logs::LogsCmd),
    Metrics(metrics::MetricsCmd),
    AntMonitor(ant_monitor::AntMonitorCmd),
    Deployments(deployments::DeploymentsCmd),
    Cluster(cluster::ClusterCmd),
}

pub async fn tool(cmd: ToolCmd) -> Result<(), anyhow::Error> {
    match cmd.tool {
        Tool::Logs(cmd) => logs::logs(cmd).await,
        Tool::Metrics(cmd) => metrics::metrics(cmd).await,
        Tool::AntMonitor(cmd) => ant_monitor::ant_monitor(cmd).await,
        Tool::Deployments(cmd) => deployments::deployments(cmd).await,
        Tool::Cluster(cmd) => cluster::cluster(cmd).await,
    }
}

/// `project`'s prod address, at its anthill.json domain.
fn prod_url(project: &str) -> Result<String, anyhow::Error> {
    let root = GitState::new().context("failed to find git root")?.root;
    let manifest =
        AnthillManifest::from_file(&root.join("projects").join(project).join("anthill.json"))
            .with_context(|| format!("no anthill.json for {project}"))?;
    let domain = manifest
        .routing
        .iter()
        .find_map(|route| route.domain_in("prod"))
        .with_context(|| format!("{project} has no domain"))?;
    Ok(format!("https://{domain}"))
}
