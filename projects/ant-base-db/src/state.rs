use std::{path::PathBuf, sync::Arc};

use ant_library::secret::format::UserHashes;

use crate::{metrics::Metrics, query::QueryRole};

/// The database a hand looks after, reached from its container.
#[derive(Clone, Debug)]
pub struct Database {
    pub host: String,
    pub port: u16,
    pub name: String,
    pub user: String,
    pub password: String,
}

impl Database {
    /// A connection to the database as `user`.
    pub fn config(&self, user: &str, password: &str) -> tokio_postgres::Config {
        let mut config = tokio_postgres::Config::new();
        config
            .host(&self.host)
            .port(self.port)
            .dbname(&self.name)
            .user(user)
            .password(password);
        config
    }
}

#[derive(Clone, Debug)]
pub struct Hand {
    pub database: Arc<Database>,
    pub clients: Arc<UserHashes>,
    /// The image's own pg_dump, the same build as the server.
    pub pg_dump: PathBuf,
    pub metrics: Metrics,
    /// The role /query runs as, ant-data-silo's. A hand without one has no /query.
    pub query: Option<Arc<QueryRole>>,
}
