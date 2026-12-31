use std::time::Duration;

use ant_host_agent::{
    client::{AntHostAgentClient, AntHostAgentClientConfig, ClientTls},
    routes::service::{EnableServiceRequest, GetServiceRequest},
};
use ant_library::{identity, sd::Role, services::host_address};
use tokio::time::Instant;
use tracing::info;

use crate::state::AntZookeeperState;

/// How long a host's ant-host-agent may stay unreachable after a deployment, like while it restarts
/// onto its own new version.
const UNREACHABLE_FOR: Duration = Duration::from_secs(60);

/// The ant-host-agent on `host`, by its full name, which resolves off the LAN too, over mutual
/// TLS as ant-zookeeper's identity: an agent serves nothing else.
pub(crate) async fn ant_host_agent(
    state: &AntZookeeperState,
    host: &str,
) -> Result<AntHostAgentClient, anyhow::Error> {
    state
        .ant_host_agent_factory
        .lock()
        .await
        .new_client(AntHostAgentClientConfig {
            endpoint: host_address(host),
            port: 3232,
            tls: ClientTls {
                files: state.identity.clone(),
                server_name: identity::server_name(
                    identity::MACHINE_SERVICE_ID,
                    host,
                    Role::Infra.as_str(),
                ),
            },
        })
}

pub async fn deploy_artifact(
    state: &AntZookeeperState,
    project: &str,
    version: &str,
    host: &str,
) -> Result<(), anyhow::Error> {
    ant_host_agent(state, host)
        .await?
        .enable_service(EnableServiceRequest {
            service_id: project.to_string(),
            version: version.to_string(),
        })
        .await?;

    Ok(())
}

/// The host reports `version` as the project's installation. Waits out an agent that doesn't
/// answer, which restarting itself doesn't, but not one that answers with another version.
pub async fn verify_deployment(
    state: &AntZookeeperState,
    project: &str,
    version: &str,
    host: &str,
) -> Result<(), anyhow::Error> {
    let deadline = Instant::now() + UNREACHABLE_FOR;
    let service = loop {
        let req = GetServiceRequest {
            service_id: project.to_string(),
        };
        // Built each time: an agent restarting itself may refuse the first connections.
        let answer = match ant_host_agent(state, host).await {
            Ok(ant_host_agent) => ant_host_agent.get_service(req).await,
            Err(e) => Err(e),
        };
        match answer {
            Ok(res) => break res.service,
            Err(e) if Instant::now() < deadline => {
                info!(host = %host, service_id = %project, "ant-host-agent not answering yet: {e:#}");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            Err(e) => return Err(e.context(format!("{host} unreachable for {UNREACHABLE_FOR:?}"))),
        }
    };

    match service {
        Some(service) if service.version == version => Ok(()),
        Some(service) => anyhow::bail!("{host} runs {project} {}, not {version}", service.version),
        None => anyhow::bail!("{host} has no {project} installed, not {version}"),
    }
}
