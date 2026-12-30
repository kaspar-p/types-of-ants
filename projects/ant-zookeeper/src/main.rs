use std::{fs::create_dir_all, net::SocketAddr, path::PathBuf, sync::Arc};

use ant_host_agent::client::RemoteAntHostAgentClientFactory;
use ant_library::rng::SystemRng;
use ant_library::secret::{format::Text, load_secret};
use ant_library::{
    find_up::find_up,
    sd::{reader::ServiceDiscovery, Role},
    services::host_address,
    tls::Files,
};
use ant_zookeeper::{
    consul::Consul,
    dns::CloudFlareDns,
    notary::{self, Server},
    secrets::{Keychain, SecretStore},
    services::ServicesFile,
    state::AntZookeeperState,
};
use ant_zookeeper_db::AntZooStorageClient;
use anyhow::Context;
use tokio::{signal, sync::Mutex};
use tokio_cron_scheduler::{Job, JobScheduler};
use tracing::{debug, error, info};

#[tokio::main]
async fn main() -> Result<(), anyhow::Error> {
    ant_library::set_global_logs("ant-zookeeper");

    debug!("Setting up state...");

    let persist_dir = std::env::var("PERSIST_DIR").context("PERSIST_DIR")?;
    let root_path = std::env::var("ANT_ZOOKEEPER_ROOT_PATH").context("ANT_ZOOKEEPER_ROOT_PATH")?;

    let root_dir = PathBuf::from(persist_dir).join(root_path);
    create_dir_all(&root_dir)?;

    // Read again whenever it's needed: only ant-matchmaker's hosts, the Consul agents, are read once.
    let services_json = find_up("services.json");
    let repository = services_json
        .parent()
        .context("services.json has no directory")?
        .to_path_buf();
    let services = ServicesFile::new(services_json);
    let matchmakers = services.read()?;

    // ant-zookeeper-db, in the laptop's own Consul, where `ah dev` registers it.
    let sd = ServiceDiscovery::new(
        dotenv::var("ANT_MATCHMAKER_HTTP_PORT")
            .context("ANT_MATCHMAKER_HTTP_PORT")?
            .parse()?,
        Role::from_env()?,
    );
    let db = AntZooStorageClient::connect_discovered(Arc::new(sd)).await?;

    let engine = ant_zookeeper::pipeline_engine::engine::PipelineEngine::new(db.pool()).await?;

    // Its identity, minted by prod's ant-notary, the one CA, before any deployment reaches a host's
    // ant-host-agent with it, and again each hour it's due. Without ant-notary it starts anyway,
    // with the certificate it has, if any.
    let notary = Arc::new(Server::new("prod", &repository)?);
    let identity_name = ant_library::identity::zookeeper_name();
    let identity_files = notary::laptop_files(&root_dir, &identity_name);
    keep_identity(&notary, &identity_files, &identity_name).await;

    // Every host's agent, any one of them reaches the cluster, as its identity. ant-matchmaker's
    // anthill.json has its HTTP port.
    let consul = Consul::new(
        matchmakers
            .list_hosts_with_service("ant-matchmaker")
            .into_iter()
            .map(|(host, _)| host_address(host))
            .collect(),
        3245,
        identity_files.clone(),
    );

    let secrets = SecretStore::new(root_dir.clone(), Arc::new(Keychain::secrets_db()));
    let renewal_secrets = secrets.clone();
    let state = AntZookeeperState {
        root_dir,
        secrets,

        services,

        db,
        engine: Arc::new(engine),

        rng: Arc::new(SystemRng),

        dns: Arc::new(Mutex::new(CloudFlareDns::new(
            load_secret("cloudflare")?.parse::<Text>()?.0,
            load_secret("cloudflare_zone_id")?.parse::<Text>()?.0,
        ))),
        acme_url: instant_acme::LetsEncrypt::Production.url().to_string(),
        acme_contact_email: std::env::var("ANT_ZOOKEEPER_ACME_CONTACT_EMAIL")
            .context("ANT_ZOOKEEPER_ACME_CONTACT_EMAIL")?,

        ant_host_agent_factory: Arc::new(Mutex::new(RemoteAntHostAgentClientFactory)),
        ant_gateway_config_factory: Arc::new(
            ant_gateway_config::client::RemoteAntGatewayConfigClientFactory {
                identity: identity_files.clone(),
            },
        ),
        consul: Arc::new(consul),
        identity: identity_files.clone(),
        registrar: notary.clone(),
    };

    let renewal_services = state.services.clone();
    let startup_state = state.clone();
    let app = ant_zookeeper::make_routes(state)?;

    // Setup the iteration thread, to slowly progress the pipeline
    let port: u16 = dotenv::var("PRIMARY_PORT")
        .context("PRIMARY_PORT")?
        .parse()?;

    let scheduler = JobScheduler::new().await.unwrap();
    scheduler
        .add(
            Job::new_async("every 1 hour", move |_, _| {
                let secrets = renewal_secrets.clone();
                let services = renewal_services.clone();
                Box::pin(async move {
                    let services = match services.read() {
                        Ok(services) => services,
                        Err(e) => {
                            error!("ANT-ERR-199: Can't renew the gateway's certificate: {e:#}");
                            return;
                        }
                    };
                    ant_zookeeper::routes::cert::renew_gateway_certificate_if_due(
                        &secrets, &services, port,
                    )
                    .await;
                })
            })
            .unwrap(),
        )
        .await
        .unwrap();
    scheduler
        .add(
            Job::new_async("every 1 hour", move |_, _| {
                let notary = notary.clone();
                let files = identity_files.clone();
                let name = identity_name.clone();
                Box::pin(async move { keep_identity(&notary, &files, &name).await })
            })
            .unwrap(),
        )
        .await
        .unwrap();
    scheduler
        .add(
            Job::new_async("every 2 seconds", move |_, _| {
                Box::pin(async move {
                    reqwest::Client::new()
                        .post(format!(
                            "http://localhost:{}/deployment/iteration",
                            port.clone()
                        ))
                        .send()
                        .await
                        .unwrap()
                        .error_for_status()
                        .unwrap();
                })
            })
            .expect("job creation"),
        )
        .await
        .expect("deployment iteration job");

    scheduler.shutdown_on_ctrl_c();

    scheduler.start().await.expect("start scheduler");

    // Loopback only: ant-zookeeper runs on the laptop and every caller (ah, ant-zookeeper-fe,
    // scripts) reaches it at localhost, so nothing else on the network should be able to.
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    debug!(
        "Starting [{}] server on [{}]...",
        ant_library::get_mode(),
        addr.to_string()
    );
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|_| panic!("failed to bind server to {port}"));
    // Holding the port, this is the only ant-zookeeper on the laptop, so no step or upload is
    // using the scratch directory yet: whatever's there, a killed run left.
    ant_zookeeper::fs::clear_scratch(&startup_state.root_dir)
        .context("clear the scratch directory")?;
    // No upload is running either, so a file no artifact names is no upload's.
    ant_zookeeper::artifacts::prune_at_startup(&startup_state)
        .await
        .context("prune artifacts")?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server failed");

    Ok(())
}

/// Mints ant-zookeeper's certificate if it has none or it's due, saying so either way.
async fn keep_identity(notary: &Server, files: &Files, name: &str) {
    match notary::keep(notary, files, name).await {
        Ok(true) => info!("Minted {name} into {}", files.dir().display()),
        Ok(false) => {}
        Err(e) => error!("ANT-ERR-218: Can't mint {name}: {e:#}"),
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => { println!("shutdown_signal");},
        _ = terminate => {println!("terminating");},
    }
}
