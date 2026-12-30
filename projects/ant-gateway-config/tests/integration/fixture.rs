use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
};

use ant_gateway_config::{
    make_routes,
    nginx::Nginx,
    render::RenderConfig,
    route::{Route, Upstream, Visibility},
    state::AntGatewayConfigState,
};
use ant_library_test::axum_test_client::TestClient;
use tempfile::TempDir;

/// Stands in for `nginx -t` and `nginx -s reload`, recording calls.
#[derive(Default)]
pub struct FakeNginx {
    pub reloads: AtomicUsize,
    /// When set, `nginx -t` rejects whatever config it's given.
    pub rejects: AtomicBool,
}

#[async_trait::async_trait]
impl Nginx for FakeNginx {
    async fn test(&self) -> Result<(), anyhow::Error> {
        if self.rejects.load(Ordering::SeqCst) {
            anyhow::bail!("nginx: [emerg] unexpected \"}}\"");
        }
        Ok(())
    }

    async fn reload(&self) -> Result<(), anyhow::Error> {
        self.reloads.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

pub struct TestFixture {
    _dir: TempDir,
    pub conf_path: PathBuf,
    pub store_path: PathBuf,
    pub nginx: Arc<FakeNginx>,
    pub client: TestClient,
}

impl TestFixture {
    pub async fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let conf_path = dir.path().join("routes.conf");
        let store_path = dir.path().join("routes.json");
        let nginx = Arc::new(FakeNginx::default());

        let state = AntGatewayConfigState::new(
            store_path.clone(),
            conf_path.clone(),
            RenderConfig {
                certificate: "/run/secrets/tls_cert".to_string(),
                certificate_key: "/run/secrets/tls_key".to_string(),
                lan_cidrs: vec!["192.168.1.0/24".to_string()],
                cache_dir: "/var/cache/nginx/ant-routes".to_string(),
                identity_dir: "/run/typesofants/tls".to_string(),
            },
            nginx.clone(),
        )
        .unwrap();
        let client = TestClient::new(make_routes(state)).await;

        TestFixture {
            _dir: dir,
            conf_path,
            store_path,
            nginx,
            client,
        }
    }

    pub fn conf(&self) -> String {
        std::fs::read_to_string(&self.conf_path).unwrap_or_default()
    }

    pub fn reloads(&self) -> usize {
        self.nginx.reloads.load(Ordering::SeqCst)
    }
}

pub fn route(project: &str, domain: &str, paths: &[&str], port: u16) -> Route {
    Route {
        project: project.to_string(),
        env: "prod".to_string(),
        domain: domain.to_string(),
        paths: paths.iter().map(|p| p.to_string()).collect(),
        visibility: Visibility::Public,
        upstreams: vec![Upstream {
            host: "antworker001.hosts.typesofants.org".to_string(),
            port,
        }],
        cache: None,
        tls: false,
        role: None,
        callers: vec![],
    }
}
