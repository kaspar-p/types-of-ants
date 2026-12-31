//! Tools for operating the typesofants fleet: its logs, its metrics, its dashboards, its
//! deployments, its tailnet, its CA, its secrets, Twilio, which sends its texts, ant-data-farm's dev
//! database's scenarios, and SQL against every database's copy in ant-data-silo, and its schema.

pub mod ant_archive;
pub mod ant_data_farm;
pub mod ant_monitor;
pub mod cluster;
pub mod db;
pub mod deployments;
pub mod logs;
pub mod metrics;
pub mod notary;
pub(crate) mod scenario;
pub mod secret;
mod series;
pub mod tailnet;
pub mod twilio;
mod window;

use std::{path::PathBuf, sync::Arc};

use ant_zookeeper::secrets::{Keychain, SecretStore};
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
    AntArchive(ant_archive::AntArchiveCmd),
    Logs(logs::LogsCmd),
    Metrics(metrics::MetricsCmd),
    AntMonitor(ant_monitor::AntMonitorCmd),
    AntDataFarm(ant_data_farm::AntDataFarmCmd),
    Deployments(deployments::DeploymentsCmd),
    Cluster(cluster::ClusterCmd),
    Tailnet(tailnet::TailnetCmd),
    Notary(notary::NotaryCmd),
    Secret(secret::SecretCmd),
    Twilio(twilio::TwilioCmd),
    Db(db::DbCmd),
}

pub async fn tool(cmd: ToolCmd) -> Result<(), anyhow::Error> {
    match cmd.tool {
        Tool::AntArchive(cmd) => ant_archive::ant_archive(cmd).await,
        Tool::Logs(cmd) => logs::logs(cmd).await,
        Tool::Metrics(cmd) => metrics::metrics(cmd).await,
        Tool::AntMonitor(cmd) => ant_monitor::ant_monitor(cmd).await,
        Tool::AntDataFarm(cmd) => ant_data_farm::ant_data_farm(cmd).await,
        Tool::Deployments(cmd) => deployments::deployments(cmd).await,
        Tool::Cluster(cmd) => cluster::cluster(cmd).await,
        Tool::Tailnet(cmd) => tailnet::tailnet(cmd).await,
        Tool::Notary(cmd) => notary::notary(cmd).await,
        Tool::Secret(cmd) => secret::secret(cmd).await,
        Tool::Twilio(cmd) => twilio::twilio(cmd).await,
        Tool::Db(cmd) => db::db(cmd).await,
    }
}

/// ant-zookeeper's state on this machine: its environments' build.cfg files and secrets.
pub(crate) fn zookeeper_root() -> Result<PathBuf, anyhow::Error> {
    let root = GitState::new().context("failed to find git root")?.root;
    Ok(root.join("projects/ant-zookeeper/dev-fs/dev-fs"))
}

/// ant-zookeeper's secrets-db on this machine, encrypted to the identity in the Keychain.
pub(crate) fn zookeeper_secrets() -> Result<SecretStore, anyhow::Error> {
    Ok(SecretStore::new(
        zookeeper_root()?,
        Arc::new(Keychain::secrets_db()),
    ))
}

/// A client for prod's internal routes, through ant-gateway, which asks for the certificate of the
/// person at the laptop.
async fn prod_client() -> Result<reqwest::Client, anyhow::Error> {
    let root = GitState::new().context("failed to find git root")?.root;
    let files = ant_zookeeper::notary::person_files(&root).await?;
    ant_library::tls::public_client(&files)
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
