//! services.json, read again each time it's needed, so an edit to it, like a project added to a
//! host, is used without restarting ant-zookeeper.

use std::path::PathBuf;

use ant_library::services::Services;
use anyhow::Context;

#[derive(Clone, Debug)]
pub struct ServicesFile {
    path: PathBuf,
}

impl ServicesFile {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// The file as it is now. It's small, read once by each request that needs it.
    pub fn read(&self) -> Result<Services, anyhow::Error> {
        Services::from_path(&self.path).with_context(|| format!("reading {}", self.path.display()))
    }
}
