use std::{path::PathBuf, sync::Arc};

use ant_gateway_config::{
    make_routes, nginx::CommandNginx, render::RenderConfig, state::AntGatewayConfigState,
};
use tracing::error;

/// Where ant-gateway's container mounts routes.d from, see its volume in docker-compose.yml.
const NGINX_CONF: &str = "/home/ant/persist/ant-gateway/routes.d/routes.conf";
/// nginx runs in ant-gateway's container. Units' PATH has no /snap/bin, where docker is.
const NGINX_TEST: [&str; 5] = ["/snap/bin/docker", "exec", "ant-gateway", "nginx", "-t"];
const NGINX_RELOAD: [&str; 6] = [
    "/snap/bin/docker",
    "exec",
    "ant-gateway",
    "nginx",
    "-s",
    "reload",
];
/// The certificate as the container sees it, ant-gateway's compose secrets.
const CERTIFICATE: &str = "/run/secrets/tls_cert";
const CERTIFICATE_KEY: &str = "/run/secrets/tls_key";
/// ant-gateway's identity, where its compose file mounts TYPESOFANTS_TLS_DIR.
const IDENTITY_DIR: &str = "/run/typesofants/tls";
/// The only sources an internal route accepts.
const LAN_CIDRS: [&str; 1] = ["192.168.1.0/24"];
/// The nginx image's cache directory, its workers' own.
const CACHE_DIR: &str = "/var/cache/nginx/ant-routes";

fn var(name: &str) -> String {
    dotenv::var(name).unwrap_or_else(|_| panic!("No {name} variable."))
}

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| p.to_string()).collect()
}

#[tokio::main]
async fn main() {
    ant_library::set_global_logs("ant-gateway-config");

    let state = AntGatewayConfigState::new(
        PathBuf::from(var("PERSIST_DIR")).join("routes.json"),
        PathBuf::from(NGINX_CONF),
        RenderConfig {
            certificate: CERTIFICATE.to_string(),
            certificate_key: CERTIFICATE_KEY.to_string(),
            lan_cidrs: strings(&LAN_CIDRS),
            cache_dir: CACHE_DIR.to_string(),
            identity_dir: IDENTITY_DIR.to_string(),
        },
        Arc::new(CommandNginx {
            test: strings(&NGINX_TEST),
            reload: strings(&NGINX_RELOAD),
        }),
    )
    .expect("load stored routes");

    // The config file may be gone, e.g. a new gateway container. nginx may not be up yet either,
    // the next route change applies everything again.
    if let Err(e) = state.apply_stored().await {
        error!(
            "ANT-ERR-159: Failed to apply the stored routes on startup: {}",
            ant_library::errors::chain(&e)
        );
    }

    let port: u16 = var("PRIMARY_PORT")
        .parse()
        .expect("PRIMARY_PORT was not u16");
    let telemetry = ant_library::metrics::Telemetry::new("ant-gateway-config");
    let app = telemetry.instrument(make_routes(state));
    telemetry.serve().await.expect("failed to serve metrics");
    let listener = ant_library::serve::listener(port)
        .await
        .unwrap_or_else(|e| panic!("failed to listen on {port}: {e:#}"));
    ant_library::serve::serve(listener, app)
        .await
        .expect("server failed");
}
