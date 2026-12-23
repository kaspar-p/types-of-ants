//! The route_dns_update step: points each of a project's route domains at the gateway, as a CNAME
//! to a name kept current elsewhere. Public names go to the home IP, internal ones to "the gateway"
//! on the LAN, `_gateway.typesofants.org`, the only record that names a host. TXT markers next to
//! the records say the route steps own them, nothing else is ever changed.

use ant_gateway_config::route::{Route, Visibility};
use ant_library::services::host_address;
use anthill_manifest::RouteDns;
use tracing::info;

use crate::{
    dns::{Dns, DnsRecord, RecordContent},
    event_loop::routes::{declared_routes, gateway_hosts},
    state::AntZookeeperState,
};

/// The home IP, kept current by ant-naming-domains.
const PUBLIC_TARGET: &str = "ip.typesofants.org";
const MARKER_PREFIX: &str = "_ant-route.";

/// The LAN name of the gateway, named like routes are for the environment it runs in: prod's is
/// `_gateway.typesofants.org`, it would be `_gateway.beta.typesofants.org` in beta.
pub(crate) fn gateway_name(env: &str) -> String {
    if env == "prod" {
        "_gateway.typesofants.org".to_string()
    } else {
        format!("_gateway.{env}.typesofants.org")
    }
}

/// Where a route's name in `env` points, and whether Cloudflare proxies it. Public prod names go
/// through Cloudflare, whose free certificate doesn't cover *.beta.typesofants.org. Internal names
/// only resolve to the LAN, at `gateway`'s name: the router rewrites the source of LAN requests sent
/// to the public IP, so the gateway couldn't tell them apart from the internet.
pub(crate) fn record_for(visibility: Visibility, env: &str, gateway: &str) -> (String, bool) {
    match visibility {
        Visibility::Internal => (gateway.to_string(), false),
        Visibility::Public => (PUBLIC_TARGET.to_string(), env == "prod"),
    }
}

fn marker_name(domain: &str) -> String {
    format!("{MARKER_PREFIX}{domain}")
}

/// Whether `name` is free, or already owned by the route steps with `marker`.
fn may_write(records: &[DnsRecord], name: &str, marker: &RecordContent) -> bool {
    let owned = records
        .iter()
        .any(|r| r.name == marker_name(name) && &r.content == marker);
    owned
        || !records
            .iter()
            .any(|r| r.name == name || r.name == marker_name(name))
}

/// Make `name` a CNAME to `target` with its marker, replacing what the route steps wrote before.
async fn write_cname(
    dns: &mut (dyn Dns + Send),
    records: &[DnsRecord],
    name: &str,
    target: String,
    proxied: bool,
    marker: &RecordContent,
) -> Result<(), anyhow::Error> {
    let wanted = RecordContent::Cname(target);
    let existing: Vec<&DnsRecord> = records.iter().filter(|r| r.name == name).collect();
    match existing.first() {
        Some(r) if r.content == wanted && r.proxied == proxied => {}
        Some(r) => dns.update_record(&r.id, name, wanted, proxied).await?,
        None => dns.create_record(name, wanted, proxied).await?,
    }
    // A CNAME can't share its name with other records.
    for extra in existing.iter().skip(1) {
        dns.delete_record(&extra.id).await?;
    }
    if !records.iter().any(|r| r.name == marker_name(name)) {
        dns.create_record(&marker_name(name), marker.clone(), false)
            .await?;
    }
    Ok(())
}

/// Make DNS hold exactly the names `revision` routes for `project` in `environment`, no revision
/// meaning none, plus the gateway's name when an internal route needs it.
pub async fn push_route_dns_step(
    state: &AntZookeeperState,
    revision: Option<&str>,
    project: &str,
    environment: &str,
) -> Result<(), anyhow::Error> {
    // An external name's records are kept elsewhere, the route steps neither write nor own them.
    let declared: Vec<Route> = match revision {
        Some(revision) => declared_routes(state, revision, project, environment)
            .await?
            .into_iter()
            .filter(|(_, dns)| *dns == RouteDns::Managed)
            .map(|(route, _)| route)
            .collect(),
        None => vec![],
    };
    let ours = RecordContent::Txt(format!("project={project} env={environment}"));
    let needs_gateway = declared
        .iter()
        .any(|r| r.visibility == Visibility::Internal);
    // Every environment's internal names point at the one gateway, named for the environment it
    // runs in.
    let services = state.services.read()?;
    let (gateway_host, gateway_env) = match gateway_hosts(&services, "ant-gateway")
        .into_iter()
        .next()
    {
        Some(gateway) => gateway,
        None if needs_gateway => anyhow::bail!("no ant-gateway for {project}'s internal routes"),
        None => ("", environment.to_string()),
    };
    let gateway = gateway_name(&gateway_env);
    let gateway_marker = RecordContent::Txt(format!("gateway env={gateway_env}"));

    let mut dns = state.dns.lock().await;
    let records = dns.list_records().await?;

    // Check every name first, so a name owned by something else changes nothing at all.
    for route in &declared {
        if !may_write(&records, &route.domain, &ours) {
            anyhow::bail!(
                "{} has DNS records {project}'s routes in {environment} didn't make, \
                 refusing to change them",
                route.domain
            );
        }
    }
    if needs_gateway && !may_write(&records, &gateway, &gateway_marker) {
        anyhow::bail!(
            "{gateway} has DNS records the route steps didn't make, refusing to change them"
        );
    }

    let owned: Vec<&str> = records
        .iter()
        .filter(|r| r.content == ours)
        .filter_map(|r| r.name.strip_prefix(MARKER_PREFIX))
        .collect();
    for name in owned
        .iter()
        .filter(|n| !declared.iter().any(|r| &r.domain == *n))
    {
        for record in records
            .iter()
            .filter(|r| r.name == *name || r.name == marker_name(name))
        {
            dns.delete_record(&record.id).await?;
        }
        info!("Removed DNS for {name}");
    }

    if needs_gateway {
        write_cname(
            &mut *dns,
            &records,
            &gateway,
            host_address(gateway_host),
            false,
            &gateway_marker,
        )
        .await?;
    }

    for route in &declared {
        let (target, proxied) = record_for(route.visibility, environment, &gateway);
        write_cname(&mut *dns, &records, &route.domain, target, proxied, &ours).await?;
        info!("DNS for {} is current", route.domain);
    }

    Ok(())
}

#[cfg(test)]
mod test {
    use ant_gateway_config::route::Visibility;

    use super::{gateway_name, record_for};

    #[test]
    fn record_for_public_prod_routes_goes_through_cloudflare() {
        assert_eq!(
            record_for(Visibility::Public, "prod", "_gateway.typesofants.org"),
            ("ip.typesofants.org".to_string(), true)
        );
    }

    /// Cloudflare's free certificate covers one level of subdomain, not *.beta.typesofants.org.
    #[test]
    fn record_for_public_beta_routes_skips_cloudflare() {
        assert_eq!(
            record_for(Visibility::Public, "beta", "_gateway.typesofants.org"),
            ("ip.typesofants.org".to_string(), false)
        );
    }

    /// Internal names of every environment point at "the gateway", never at a host.
    #[test]
    fn record_for_internal_routes_points_at_the_gateway() {
        for env in ["prod", "beta"] {
            assert_eq!(
                record_for(Visibility::Internal, env, "_gateway.typesofants.org"),
                ("_gateway.typesofants.org".to_string(), false)
            );
        }
    }

    #[test]
    fn gateway_name_follows_the_route_naming_rule() {
        assert_eq!(gateway_name("prod"), "_gateway.typesofants.org");
        assert_eq!(gateway_name("beta"), "_gateway.beta.typesofants.org");
    }
}
