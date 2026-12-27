use ant_library::{
    identity,
    sd::{
        reader::{ServiceDiscovery, ServiceEndpoint},
        writer::SCHEME_META,
    },
};
use ant_zookeeper::notary::{self, Server};
use anyhow::Context;
use clap_complete::engine::{ArgValueCandidates, ArgValueCompleter};
use tracing::{debug, info};

use crate::complete::{complete_hosts, complete_projects};
use crate::git::GitState;

#[derive(clap::Args)]
pub struct CurlCmd {
    /// Service to reach, in the form "service", "service:env", or "service:env/path".
    /// Environment defaults to "dev". Examples:
    ///   ant-on-the-web
    ///   ant-on-the-web:prod
    ///   ant-on-the-web:prod/api/ants
    #[arg(add = ArgValueCompleter::new(complete_projects))]
    service_env: String,

    /// The host whose instance to reach, like antworker007, for a service on every host like
    /// ant-host-agent. Any instance without it.
    #[arg(long, add = ArgValueCandidates::new(complete_hosts))]
    host: Option<String>,

    /// Additional arguments forwarded verbatim to curl.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<String>,
}

pub async fn curl(cmd: CurlCmd) -> Result<(), anyhow::Error> {
    let (service, env, path) = parse_arg(&cmd.service_env);

    let (sd, _) = service_discovery(&env)?;
    let endpoint = resolve(&service, &env, cmd.host.as_deref()).await?;
    let instance = sd
        .resolve_catalog(&service)
        .await?
        .into_iter()
        .find(|instance| instance.node == endpoint.node)
        .with_context(|| format!("{service} on {} isn't in the catalog", endpoint.node))?;

    let mut curl = tokio::process::Command::new("curl");
    match instance.meta.get(SCHEME_META).map(String::as_str) {
        // Mutual TLS, as the person at the laptop: the URL names the server's identity, and curl
        // connects to its address and requires a certificate naming it.
        Some("https") => {
            let root = GitState::new()?.root;
            let user = identity::user_name(&std::env::var("USER").context("USER")?);
            let files = notary::laptop_files(&root, &user);
            if notary::keep(&Server::new("prod", &root)?, &files, &user).await? {
                info!("Minted {user} into {}", files.dir().display());
            }
            let role = instance.meta.get("role").context("no role in its meta")?;
            let name = identity::server_name(&service, &endpoint.node, role);
            let port = endpoint.port;
            let url = format!("https://{name}:{port}{path}");
            debug!("Calling: {url}");
            curl.arg(&url)
                .arg("--connect-to")
                .arg(format!("{name}:{port}:{}:{port}", endpoint.address))
                .arg("--cert")
                .arg(files.dir().join(identity::CERTIFICATE_FILE))
                .arg("--key")
                .arg(files.dir().join(identity::KEY_FILE))
                .arg("--cacert")
                .arg(files.dir().join(identity::ROOTS_FILE));
        }
        _ => {
            let url = format!("http://{}:{}{path}", endpoint.address, endpoint.port);
            debug!("Calling: {url}");
            curl.arg(&url);
        }
    }

    let mut child = curl
        .arg("--no-progress-meter")
        .arg("--fail-with-body")
        .args(&cmd.args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("failed to curl")?;

    let handles = ant_library_process::prefix_log(&service, &mut child).context("logs")?;

    let status = child.wait().await.context("curl failed")?;
    futures::future::join_all(handles).await;

    info!("{status}");

    std::process::exit(status.code().unwrap_or(1));
}

/// Parses "service", "service:env", or "service:env/path" into (service, env, path).
fn parse_arg(input: &str) -> (String, String, String) {
    let (service_env, path) = match input.find('/') {
        Some(idx) => (&input[..idx], input[idx..].to_string()),
        None => (input, String::new()),
    };

    let (service, env) = match service_env.split_once(':') {
        Some((s, e)) => (s.to_string(), e.to_string()),
        None => (service_env.to_string(), "dev".to_string()),
    };

    (service, env, path)
}

/// Service discovery in `env`, through the local Consul agent `ah dev` runs for it, and what to do
/// when it isn't running.
pub(crate) fn service_discovery(env: &str) -> Result<(ServiceDiscovery, String), anyhow::Error> {
    let git = GitState::new()?;
    let build_cfg = git.root.join("secrets").join("dev").join("build.cfg");
    let vars = ant_library::env::env_vars_to_map(&build_cfg)
        .context("failed to read secrets/dev/build.cfg")?;

    let (port_key, not_running_hint) = if env == "dev" {
        (
            "ANT_MATCHMAKER_HTTP_PORT",
            "run `ah dev ant-matchmaker` first".to_string(),
        )
    } else {
        (
            "ANT_MATCHMAKER_CLIENT_HTTP_PORT",
            "run `ah dev ant-matchmaker client` first to connect to the typesofants cluster"
                .to_string(),
        )
    };

    let consul_port: u16 = vars
        .get(port_key)
        .with_context(|| format!("{port_key} not set in build.cfg"))?
        .parse()?;

    Ok((
        ServiceDiscovery::new(consul_port, env.parse()?),
        not_running_hint,
    ))
}

pub(crate) async fn resolve(
    service: &str,
    env: &str,
    host: Option<&str>,
) -> Result<ServiceEndpoint, anyhow::Error> {
    let (sd, not_running_hint) = service_discovery(env)?;
    let endpoints = sd.resolve_all(service).await;
    anyhow::ensure!(
        !endpoints.is_empty(),
        "service '{service}' not found in {env} Consul — {not_running_hint}"
    );
    choose(endpoints, host)
}

/// The instance on `host`, or any instance without one.
fn choose(
    endpoints: Vec<ServiceEndpoint>,
    host: Option<&str>,
) -> Result<ServiceEndpoint, anyhow::Error> {
    let Some(host) = host else {
        return endpoints.into_iter().next().context("no instances");
    };
    let nodes: Vec<String> = endpoints.iter().map(|e| e.node.clone()).collect();
    endpoints
        .into_iter()
        .find(|e| e.node == host)
        .with_context(|| format!("no instance on {host}, only on {}", nodes.join(", ")))
}

#[cfg(test)]
mod test {
    use ant_library::sd::reader::ServiceEndpoint;

    use super::choose;

    fn on(node: &str) -> ServiceEndpoint {
        ServiceEndpoint {
            node: node.to_string(),
            address: format!("{node}.hosts.typesofants.org"),
            port: 3232,
        }
    }

    #[test]
    fn choose_the_instance_on_the_host() {
        let endpoints = vec![on("antworker001"), on("antworker007"), on("antworker002")];

        let endpoint = choose(endpoints, Some("antworker007")).unwrap();

        assert_eq!(endpoint.node, "antworker007");
    }

    #[test]
    fn choose_any_instance_without_a_host() {
        assert!(choose(vec![on("antworker001")], None).is_ok());
    }

    /// Another host's instance would answer for a host it isn't, like a DELETE removing a service
    /// from the wrong host.
    #[test]
    fn choose_no_instance_on_a_host_without_one() {
        let error = choose(vec![on("antworker001")], Some("antworker009")).unwrap_err();

        assert!(error.to_string().contains("antworker001"), "{error}");
    }
}
