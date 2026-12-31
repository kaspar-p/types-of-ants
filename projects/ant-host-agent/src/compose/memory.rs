//! Compose kept in memory, for tests: which installation each project's containers were last
//! brought up to, the way systemd::memory keeps which installation a unit runs.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Mutex,
};

use super::Compose;

#[derive(Debug, Default)]
pub struct MemoryCompose {
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    /// Each project's installation, like "v1.1", that its containers were last brought up to.
    up: HashMap<String, String>,
    /// Installations whose containers never become healthy.
    failing: HashSet<String>,
}

impl MemoryCompose {
    /// `installation`'s containers start but never become healthy, so bringing it up fails.
    pub fn fail(&self, installation: &str) {
        self.state
            .lock()
            .unwrap()
            .failing
            .insert(installation.to_string());
    }

    /// The installation `project`'s containers were last brought up to, none if never.
    pub fn brought_up(&self, project: &str) -> Option<String> {
        self.state.lock().unwrap().up.get(project).cloned()
    }
}

#[async_trait::async_trait]
impl Compose for MemoryCompose {
    async fn up(
        &self,
        project: &str,
        installation: &Path,
        _environment: &[(String, String)],
    ) -> Result<(), anyhow::Error> {
        let installation = std::fs::canonicalize(installation)?
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let mut state = self.state.lock().unwrap();
        // Its containers are recreated either way: a failing one's are there, unhealthy.
        state.up.insert(project.to_string(), installation.clone());
        anyhow::ensure!(
            !state.failing.contains(&installation),
            "{installation}'s containers never became healthy"
        );
        Ok(())
    }
}
