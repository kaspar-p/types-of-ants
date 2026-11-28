use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context;
use tokio::sync::Mutex;
use tracing::{info, warn};

use crate::{
    nginx::Nginx,
    render::{render, RenderConfig},
    route::Route,
};

#[derive(Debug, thiserror::Error)]
pub enum RouteError {
    #[error("invalid route: {0}")]
    Invalid(String),
    #[error("conflicts with {0}")]
    Conflict(String),
    /// nginx refused the config or the reload, the last good config is still in place.
    #[error("nginx rejected the config: {0}")]
    Rejected(String),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

/// The domains ant-gateway's nginx.conf serves itself. A generated server for one would be defined
/// first and take it over, so their routes stay there until they move into routes.
const GATEWAY_DOMAINS: [&str; 2] = ["typesofants.org", "beta.typesofants.org"];

struct Inner {
    store_path: PathBuf,
    conf_path: PathBuf,
    render: RenderConfig,
    nginx: Arc<dyn Nginx>,
    /// The applied routes. Held across a change, so changes apply one at a time.
    routes: Mutex<Vec<Route>>,
}

/// The routes, where they're stored, and the nginx config made from them.
#[derive(Clone)]
pub struct AntGatewayConfigState {
    inner: Arc<Inner>,
}

/// Write by renaming a temporary file, so a reader never sees half a file. Creates the directory,
/// which nginx's container may not have made yet.
fn write_atomically(path: &Path, content: &str) -> Result<(), anyhow::Error> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, content).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("rename to {}", path.display()))?;
    Ok(())
}

fn read_if_exists(path: &Path) -> Result<Option<String>, anyhow::Error> {
    match std::fs::read_to_string(path) {
        Ok(content) => Ok(Some(content)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("read {}", path.display())),
    }
}

impl AntGatewayConfigState {
    /// Loads the stored routes from `store_path`, if any.
    pub fn new(
        store_path: PathBuf,
        conf_path: PathBuf,
        render: RenderConfig,
        nginx: Arc<dyn Nginx>,
    ) -> Result<Self, anyhow::Error> {
        let routes = match read_if_exists(&store_path)? {
            Some(json) => serde_json::from_str(&json)
                .with_context(|| format!("parse {}", store_path.display()))?,
            None => vec![],
        };

        Ok(Self {
            inner: Arc::new(Inner {
                store_path,
                conf_path,
                render,
                nginx,
                routes: Mutex::new(routes),
            }),
        })
    }

    pub async fn routes(&self) -> Vec<Route> {
        self.inner.routes.lock().await.clone()
    }

    /// Add a route, or replace the one with the same project, env and domain.
    pub async fn put(&self, route: Route) -> Result<(), RouteError> {
        route
            .validate()
            .map_err(|e| RouteError::Invalid(format!("{e:#}")))?;

        if GATEWAY_DOMAINS.contains(&route.domain.as_str()) {
            return Err(RouteError::Conflict(format!(
                "{} is served by ant-gateway's own nginx.conf",
                route.domain
            )));
        }

        let mut routes = self.inner.routes.lock().await;
        if let Some(other) = routes.iter().find(|r| route.conflicts_with(r)) {
            return Err(RouteError::Conflict(format!(
                "{} ({}) on {}",
                other.project, other.env, other.domain
            )));
        }

        let mut next: Vec<Route> = routes
            .iter()
            .filter(|r| !r.same_key(&route))
            .cloned()
            .collect();
        next.push(route);
        self.apply(&next).await?;
        *routes = next;
        Ok(())
    }

    /// Remove a route. Succeeds when there's no such route.
    pub async fn delete(&self, project: &str, env: &str, domain: &str) -> Result<(), RouteError> {
        let mut routes = self.inner.routes.lock().await;
        let next: Vec<Route> = routes
            .iter()
            .filter(|r| !(r.project == project && r.env == env && r.domain == domain))
            .cloned()
            .collect();
        if next.len() == routes.len() {
            return Ok(());
        }
        self.apply(&next).await?;
        *routes = next;
        Ok(())
    }

    /// Render the stored routes, e.g. on startup, when the config file may be gone.
    pub async fn apply_stored(&self) -> Result<(), RouteError> {
        let routes = self.inner.routes.lock().await;
        self.apply(&routes).await
    }

    /// Write the config for `routes`, check it, reload, then store the routes. A config nginx
    /// rejects is replaced by the previous one again.
    async fn apply(&self, routes: &[Route]) -> Result<(), RouteError> {
        let conf_path = &self.inner.conf_path;
        let previous = read_if_exists(conf_path)?;
        write_atomically(conf_path, &render(routes, &self.inner.render))?;

        let loaded = match self.inner.nginx.test().await {
            Ok(()) => self.inner.nginx.reload().await,
            Err(e) => Err(e),
        };
        if let Err(e) = loaded {
            warn!("ANT-ERR-158: nginx rejected the routes, restoring the last config: {e:#}");
            match &previous {
                Some(previous) => write_atomically(conf_path, previous)?,
                None => std::fs::remove_file(conf_path).context("remove rejected config")?,
            }
            return Err(RouteError::Rejected(format!("{e:#}")));
        }

        let json = serde_json::to_string_pretty(routes).context("serialize routes")?;
        write_atomically(&self.inner.store_path, &json)?;
        info!("Applied {} routes", routes.len());
        Ok(())
    }
}
