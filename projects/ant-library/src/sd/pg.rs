use bb8::ManageConnection;
use prometheus_client::metrics::histogram::Histogram;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::time::Instant;
use tokio::task::JoinHandle;
use tokio_postgres::{config::SslMode, Client, NoTls};
use tracing::debug;

use crate::identity;
use crate::sd::reader::{ServiceDiscovery, ServiceEndpoint};
use crate::tls::{Files, PostgresClient};

pub struct TrackedConnection {
    _handle: JoinHandle<Result<(), tokio_postgres::Error>>,
    conn: Client,
    host: String,
    pub port: u16,
    /// When the pool last handed it out, to time how long it's held.
    checked_out_at: Option<Instant>,
}

impl Deref for TrackedConnection {
    type Target = Client;
    fn deref(&self) -> &Self::Target {
        &self.conn
    }
}

impl DerefMut for TrackedConnection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.conn
    }
}

enum ServiceRef {
    Static {
        host: String,
        port: u16,
    },
    Dynamic {
        sd: Arc<ServiceDiscovery>,
        service: String,
    },
}

impl ServiceRef {
    async fn resolve(&self) -> Option<ServiceEndpoint> {
        match self {
            ServiceRef::Static { host, port } => Some(ServiceEndpoint {
                node: host.clone(),
                address: host.clone(),
                port: *port,
                meta: Default::default(),
                tags: vec![],
            }),
            ServiceRef::Dynamic { sd, service } => sd.resolve(service).await,
        }
    }
}

/// How a service logs in to its database.
#[derive(Clone)]
pub enum Login {
    /// As the database's owner, over TCP without TLS or a password: dev's databases, which have
    /// no identity and let every login in (projects/ant-base-db/pg_hba.dev.conf).
    Owner,
    /// With the service's identity, over TLS, as the role its certificate names, requiring the
    /// database's certificate to carry the database's name: every fleet database's.
    Identity(Box<Files>),
}

enum Connect {
    Password {
        user: String,
        password: String,
    },
    /// The database's name, `service.<database>.<role>` in the caller's role.
    Identity {
        files: Box<Files>,
        tls: Box<PostgresClient>,
        database: String,
    },
}

pub struct PostgresManager {
    source: ServiceRef,
    dbname: String,
    login: Connect,
    held_seconds: Histogram,
}

/// Half a millisecond to 8 seconds: a query on the LAN is a few milliseconds.
fn held_buckets() -> Histogram {
    crate::metrics::seconds_histogram(0.0005, 8.0)
}

impl PostgresManager {
    /// Connect to a fixed host:port — the endpoint never changes.
    pub fn new_static(
        host: impl Into<String>,
        port: u16,
        dbname: impl Into<String>,
        user: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            source: ServiceRef::Static {
                host: host.into(),
                port,
            },
            dbname: dbname.into(),
            login: Connect::Password {
                user: user.into(),
                password: password.into(),
            },
            held_seconds: held_buckets(),
        }
    }

    /// Connect via Consul service discovery — endpoint is re-resolved on every
    /// new connection and recycled when it changes.
    pub fn new_dynamic(
        sd: Arc<ServiceDiscovery>,
        service: impl Into<String>,
        dbname: impl Into<String>,
        login: Login,
    ) -> Self {
        let service = service.into();
        let login = match login {
            // Dev's databases never ask for the password.
            Login::Owner => Connect::Password {
                user: crate::db::OWNER.to_string(),
                password: String::new(),
            },
            Login::Identity(files) => Connect::Identity {
                tls: Box::new(PostgresClient::new((*files).clone())),
                database: identity::service_name(&service, sd.role().as_str()),
                files,
            },
        };
        Self {
            source: ServiceRef::Dynamic { sd, service },
            dbname: dbname.into(),
            login,
            held_seconds: held_buckets(),
        }
    }

    /// Seconds each checkout held its connection, recorded as it's given back. A DAO checks out
    /// once a query, so this is a query's time as the service sees it.
    pub fn held_seconds(&self) -> Histogram {
        self.held_seconds.clone()
    }
}

#[derive(thiserror::Error, Debug)]
pub enum PoolError {
    #[error("service not found: {0}")]
    ServiceNotFound(String),

    #[error("connection failed: {0:?}")]
    ConnectFailed(tokio_postgres::Error),

    #[error("endpoint changed")]
    EndpointChanged,

    #[error("connection closed")]
    ConnectionClosed,

    #[error("{0:#}")]
    Tls(anyhow::Error),
}

impl From<tokio_postgres::Error> for PoolError {
    fn from(e: tokio_postgres::Error) -> Self {
        Self::ConnectFailed(e)
    }
}

pub fn make_connection_string(
    username: &str,
    password: &str,
    host: &str,
    port: u16,
    db_name: &str,
) -> String {
    format!("postgresql://{username}:{password}@{host}:{port}/{db_name}")
}

/// The endpoint's address as an IP: Consul's, or the first its host name resolves to.
async fn address(ep: &ServiceEndpoint) -> Result<std::net::IpAddr, PoolError> {
    if let Ok(ip) = ep.address.parse() {
        return Ok(ip);
    }
    tokio::net::lookup_host((ep.address.as_str(), ep.port))
        .await
        .ok()
        .and_then(|mut addresses| addresses.next())
        .map(|address| address.ip())
        .ok_or_else(|| PoolError::ServiceNotFound(ep.address.clone()))
}

impl ManageConnection for PostgresManager {
    type Connection = TrackedConnection;
    type Error = PoolError;

    async fn connect(&self) -> Result<Self::Connection, Self::Error> {
        let ep = self.source.resolve().await.ok_or_else(|| {
            PoolError::ServiceNotFound(match &self.source {
                ServiceRef::Static { host, .. } => host.clone(),
                ServiceRef::Dynamic { service, .. } => service.clone(),
            })
        })?;

        let mut config = tokio_postgres::Config::new();
        config.port(ep.port);
        config.dbname(&self.dbname);

        let (client, handle) = match &self.login {
            Connect::Password { user, password } => {
                debug!(
                    "Connecting to database: {}",
                    make_connection_string(user, "[redacted]", &ep.address, ep.port, &self.dbname)
                );
                config.host(&ep.address).user(user).password(password);
                let (client, connection) = config.connect(NoTls).await?;
                (client, tokio::spawn(connection))
            }
            // The certificate is checked against `host`, the database's name; `hostaddr` is
            // where it is. The role is the one the service's certificate names.
            Connect::Identity {
                files,
                tls,
                database,
            } => {
                let user = files.name().map_err(PoolError::Tls)?;
                debug!(
                    "Connecting to database {database} at {}:{} as {user}",
                    ep.address, ep.port
                );
                config
                    .host(database)
                    .hostaddr(address(&ep).await?)
                    .user(&user)
                    .ssl_mode(SslMode::Require);
                let connector = tls.connector().map_err(PoolError::Tls)?;
                let (client, connection) = config.connect(connector).await?;
                (client, tokio::spawn(connection))
            }
        };

        Ok(TrackedConnection {
            _handle: handle,
            conn: client,
            host: ep.address,
            port: ep.port,
            checked_out_at: None,
        })
    }

    /// bb8 checks every connection it hands out (`test_on_check_out`, on by default), so a
    /// valid one is a checkout.
    async fn is_valid(&self, conn: &mut Self::Connection) -> Result<(), Self::Error> {
        if conn.conn.is_closed() {
            return Err(PoolError::ConnectionClosed);
        }
        // Static connections never change endpoint; skip the resolve.
        if let ServiceRef::Dynamic { .. } = &self.source {
            match self.source.resolve().await {
                Some(ref ep) if ep.address == conn.host && ep.port == conn.port => {}
                _ => return Err(PoolError::EndpointChanged),
            }
        }
        conn.checked_out_at = Some(Instant::now());
        Ok(())
    }

    /// bb8 asks as each connection is given back, so this is where a checkout ends.
    fn has_broken(&self, conn: &mut Self::Connection) -> bool {
        if let Some(checked_out_at) = conn.checked_out_at.take() {
            self.held_seconds
                .observe(checked_out_at.elapsed().as_secs_f64());
        }
        conn.conn.is_closed()
    }
}
