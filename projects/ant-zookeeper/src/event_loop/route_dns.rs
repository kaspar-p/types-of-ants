//! The route_dns_update step: points each of a project's route domains at the gateway, as a CNAME
//! to a name that's kept current elsewhere, so no IP is ever written here. A TXT marker next to
//! each name says which project's route steps own it, nothing else is ever changed.

use ant_gateway_config::route::Visibility;
use anyhow::Context;
use tracing::info;

use crate::{
    dns::{DnsRecord, RecordContent},
    event_loop::routes::{declared_routes, hosts_running},
    state::AntZookeeperState,
};

/// The home IP, kept current by ant-naming-domains.
const PUBLIC_TARGET: &str = "ip.typesofants.org";
const MARKER_PREFIX: &str = "_ant-route.";

/// Where a route's name points, and whether Cloudflare proxies it. Public prod names go through
/// Cloudflare, whose free certificate doesn't cover *.beta.typesofants.org. Internal names point at
/// the gateway's LAN address, `{host}.hosts.typesofants.org`.
pub(crate) fn record_for(visibility: Visibility, env: &str, gateway_host: &str) -> (String, bool) {
    match visibility {
        Visibility::Internal => (format!("{gateway_host}.hosts.typesofants.org"), false),
        Visibility::Public => (PUBLIC_TARGET.to_string(), env == "prod"),
    }
}

fn marker_name(domain: &str) -> String {
    format!("{MARKER_PREFIX}{domain}")
}

/// Make DNS hold exactly the names `revision` routes for `project` in `environment`, no revision
/// meaning none.
pub async fn push_route_dns_step(
    state: &AntZookeeperState,
    revision: Option<&str>,
    project: &str,
    environment: &str,
) -> Result<(), anyhow::Error> {
    let declared = match revision {
        Some(revision) => declared_routes(state, revision, project, environment).await?,
        None => vec![],
    };
    let gateway = hosts_running(state, "ant-gateway", environment)
        .into_iter()
        .next();
    let ours = RecordContent::Txt(format!("project={project} env={environment}"));

    let dns = state.dns.lock().await;
    let records = dns.list_records().await?;
    let at =
        |name: &str| -> Vec<&DnsRecord> { records.iter().filter(|r| r.name == name).collect() };
    let owned: Vec<String> = records
        .iter()
        .filter(|r| r.content == ours)
        .filter_map(|r| r.name.strip_prefix(MARKER_PREFIX))
        .map(str::to_string)
        .collect();

    // Check every name first, so a name owned by something else changes nothing at all.
    for route in &declared {
        let name = &route.domain;
        if !owned.contains(name) && !(at(name).is_empty() && at(&marker_name(name)).is_empty()) {
            anyhow::bail!(
                "{name} has DNS records {project}'s routes in {environment} didn't make, \
                 refusing to change them"
            );
        }
    }

    for name in owned
        .iter()
        .filter(|n| !declared.iter().any(|r| &r.domain == *n))
    {
        for record in at(name).into_iter().chain(at(&marker_name(name))) {
            dns.delete_record(&record.id).await?;
        }
        info!("Removed DNS for {name}");
    }

    for route in &declared {
        let name = &route.domain;
        let gateway_host = match route.visibility {
            Visibility::Internal => {
                gateway.with_context(|| format!("no ant-gateway in {environment} for {name}"))?
            }
            Visibility::Public => "",
        };
        let (target, proxied) = record_for(route.visibility, environment, gateway_host);
        let wanted = RecordContent::Cname(target);

        let existing = at(name);
        match existing.first() {
            Some(r) if r.content == wanted && r.proxied == proxied => {}
            Some(r) => dns.update_record(&r.id, name, wanted, proxied).await?,
            None => dns.create_record(name, wanted, proxied).await?,
        }
        // A CNAME can't share its name with other records.
        for extra in existing.iter().skip(1) {
            dns.delete_record(&extra.id).await?;
        }
        if at(&marker_name(name)).is_empty() {
            dns.create_record(&marker_name(name), ours.clone(), false)
                .await?;
        }
        info!("DNS for {name} is current");
    }

    Ok(())
}

#[cfg(test)]
mod test {
    use ant_gateway_config::route::Visibility;

    use super::record_for;

    #[test]
    fn record_for_public_prod_routes_goes_through_cloudflare() {
        assert_eq!(
            record_for(Visibility::Public, "prod", "antworker001"),
            ("ip.typesofants.org".to_string(), true)
        );
    }

    /// Cloudflare's free certificate covers one level of subdomain, not *.beta.typesofants.org.
    #[test]
    fn record_for_public_beta_routes_skips_cloudflare() {
        assert_eq!(
            record_for(Visibility::Public, "beta", "antworker002"),
            ("ip.typesofants.org".to_string(), false)
        );
    }

    /// Only resolves to something reachable from inside the LAN.
    #[test]
    fn record_for_internal_routes_points_at_the_gateway_on_the_lan() {
        assert_eq!(
            record_for(Visibility::Internal, "prod", "antworker001"),
            ("antworker001.hosts.typesofants.org".to_string(), false)
        );
    }
}
