use std::{path::PathBuf, sync::Arc};

use crate::{auth::Clients, metrics::Metrics};

/// The database a hand looks after, reached from its container.
#[derive(Clone, Debug)]
pub struct Database {
    pub host: String,
    pub port: u16,
    pub name: String,
    pub user: String,
    pub password: String,
}

#[derive(Clone, Debug)]
pub struct Hand {
    pub database: Arc<Database>,
    pub clients: Arc<Clients>,
    /// The image's own pg_dump, the same build as the server.
    pub pg_dump: PathBuf,
    pub metrics: Metrics,
}
