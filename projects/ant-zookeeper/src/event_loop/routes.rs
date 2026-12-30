//! The route_update step: tells the gateway's ant-gateway-config where a project's environment is
//! reachable, from the routes in its anthill.json.

use ant_gateway_config::{
    api::DeleteRouteRequest,
    route::{Route, RouteCache, Upstream, Visibility},
};
use ant_library::services::{host_address, Services};
use anthill_manifest::{RouteDns, RouteVisibility};
use anyhow::Context;
use tracing::info;

use crate::{
    event_loop::replicate::artifact_manifest, fs::artifact_persist_dir, state::AntZookeeperState,
};

/// The hosts in `environment` that run `project`, by services.json.
pub(crate) fn hosts_running(
    state: &AntZookeeperState,
    project: &str,
    environment: &str,
) -> Result<Vec<String>, anyhow::Error> {
    Ok(state
        .services
        .read()?
        .list_hosts_with_service(project)
        .into_iter()
        .filter(|(_, instance)| instance.env.to_string() == environment)
        .map(|(host, _)| host.to_string())
        .collect())
}

/// The hosts running `project`, part of the gateway, with the environment each runs it in. There's
/// one gateway for every environment, where the router sends ports 80 and 443: a beta name reaching
/// another environment's gateway would be answered by it, or need a port of its own.
pub(crate) fn gateway_hosts<'a>(services: &'a Services, project: &str) -> Vec<(&'a str, String)> {
    services
        .list_hosts_with_service(project)
        .into_iter()
        .map(|(host, instance)| (host, instance.env.to_string()))
        .collect()
}

/// The routes `revision`'s anthill.json declares for `project` in `environment`, each with who
/// keeps its DNS.
pub(crate) async fn declared_routes(
    state: &AntZookeeperState,
    revision: &str,
    project: &str,
    environment: &str,
) -> Result<Vec<(Route, RouteDns)>, anyhow::Error> {
    // Every architecture's build has the same anthill.json, any of them will do.
    let arch = state
        .db
        .list_artifacts_for_revision_id(revision)
        .await?
        .into_iter()
        .find(|(_, artifact_project, ..)| artifact_project == project)
        .map(|(_, _, arch, ..)| arch)
        .with_context(|| format!("no artifact of {project} for {revision}"))?;
    let (_, _, artifact) = state
        .db
        .get_artifact_by_revision(revision, project, Some(&arch))
        .await?
        .with_context(|| format!("no {arch:?} artifact of {project} for {revision}"))?;
    let artifact = artifact_persist_dir(&state.root_dir).join(artifact);
    let manifest = tokio::task::spawn_blocking(move || artifact_manifest(&artifact)).await??;

    let routes: Vec<&anthill_manifest::Route> = manifest.routing.iter().collect();
    if routes.is_empty() {
        return Ok(vec![]);
    }
    let port = manifest
        .ports
        .as_ref()
        .and_then(|p| p.primary)
        .with_context(|| format!("{project} has routes but no primary port"))?;
    let tls = manifest.tls.as_ref().is_some_and(|tls| tls.serves());
    let callers = route_callers(&manifest, environment)?;
    // Global infrastructure serves every environment as infra, its routes still its environment's.
    let role = super::observability::role(&manifest, environment)?;
    let role = (role.as_str() != environment).then(|| role.as_str().to_string());
    let upstreams: Vec<Upstream> = hosts_running(state, project, environment)?
        .into_iter()
        .map(|host| Upstream {
            host: host_address(&host),
            port,
        })
        .collect();

    routes
        .into_iter()
        .map(|route| {
            let gateway_route = Route {
                project: project.to_string(),
                env: environment.to_string(),
                domain: route
                    .domain_in(environment)
                    .with_context(|| format!("a route of {project} has no domain"))?,
                paths: route.paths.clone(),
                visibility: match route.visibility {
                    RouteVisibility::Public => Visibility::Public,
                    RouteVisibility::Internal => Visibility::Internal,
                },
                upstreams: upstreams.clone(),
                cache: route.cache.as_ref().map(|cache| RouteCache {
                    paths: cache.paths.clone(),
                    cookie: cache.cookie.clone(),
                    seconds: cache.seconds,
                }),
                tls,
                role: role.clone(),
                callers: match route.visibility {
                    RouteVisibility::Internal => callers.clone(),
                    RouteVisibility::Public => vec![],
                },
            };
            Ok((gateway_route, route.dns))
        })
        .collect()
}

/// The names of the certificates the project's internal routes let through: its tls.callers in
/// `environment`, each of which ant-gateway must name. Refused for an entry naming many, like
/// `user.*`.
fn route_callers(
    manifest: &anthill_manifest::AnthillManifest,
    environment: &str,
) -> Result<Vec<String>, anyhow::Error> {
    let Some(tls) = &manifest.tls else {
        return Ok(vec![]);
    };
    let mut names = vec![];
    for entry in &tls.callers {
        names.extend(ant_library::tls::names(entry, environment).with_context(|| {
            format!(
                "{}'s internal routes let each caller through by name, not {entry:?}",
                manifest.project
            )
        })?);
    }
    Ok(names)
}

/// Make the gateway's ant-gateway-config serve exactly the routes `revision` declares for `project`
/// in `environment`: no revision means none. Routes of other projects and environments aren't
/// touched.
pub async fn push_routes_step(
    state: &AntZookeeperState,
    revision: Option<&str>,
    project: &str,
    environment: &str,
) -> Result<(), anyhow::Error> {
    let declared = match revision {
        Some(revision) => declared_routes(state, revision, project, environment)
            .await?
            .into_iter()
            .map(|(route, _)| route)
            .collect(),
        None => vec![],
    };

    let services = state.services.read()?;
    let gateways = gateway_hosts(&services, "ant-gateway-config");
    if gateways.is_empty() && !declared.is_empty() {
        anyhow::bail!("no ant-gateway-config to send {project}'s routes in {environment} to");
    }

    for (gateway, _) in gateways {
        let client = state
            .ant_gateway_config_factory
            .new_client(&host_address(gateway))?;

        for stale in client.list_routes().await? {
            let ours = stale.project == project && stale.env == environment;
            if ours && !declared.iter().any(|r| r.domain == stale.domain) {
                info!("Removing route {} from {gateway}", stale.domain);
                client
                    .delete_route(&DeleteRouteRequest {
                        project: stale.project,
                        env: stale.env,
                        domain: stale.domain,
                    })
                    .await?;
            }
        }

        for route in &declared {
            info!("Sending route {} to {gateway}", route.domain);
            client.put_route(route).await?;
        }
    }

    Ok(())
}
