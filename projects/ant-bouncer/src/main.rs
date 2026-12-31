//! `ant-bouncer`, in a service's installation: serves its anthill.json's `bouncer` port as the
//! service's identity, from TYPESOFANTS_TLS_DIR, forwarding to the port it's in front of on
//! 127.0.0.1. ant-host-agent writes the unit running it, `<service_id>-bouncer.service`.

use anyhow::Context;

#[tokio::main]
async fn main() -> Result<(), anyhow::Error> {
    ant_library::set_global_logs("ant-bouncer");

    let path = std::env::current_dir()?.join("anthill.json");
    let manifest = anthill_manifest::AnthillManifest::from_file(&path)
        .with_context(|| format!("reading {}", path.display()))?;
    let port = manifest
        .ports
        .as_ref()
        .and_then(|ports| ports.bouncer.as_ref())
        .map(|bouncer| bouncer.port)
        .with_context(|| format!("{} has no bouncer port", manifest.project))?;
    let role = ant_library::tls::role_of(&manifest)?;
    let files = ant_library::tls::Files::from_env()
        .context("no TYPESOFANTS_TLS_DIR, ant-bouncer serves only as the service's identity")?;

    let listener = ant_library::serve::listener(port).await?;
    tracing::info!("Serving {port} as {}'s identity", manifest.project);
    ant_bouncer::serve(listener, files, &manifest, role).await
}
