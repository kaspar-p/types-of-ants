//! Calls from one service to another, found through service discovery: over mutual TLS when the
//! callee registered `https`, presenting this process's identity and requiring the callee's
//! certificate to name the callee, and over plain HTTP when it registered `http`, as `ah dev`'s
//! services do. An instance registered by hand serving `https`, like a friend's storage node, is
//! reached over its own public TLS. docs/design/2026-12-13-mtls.md, What Rust code does.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use reqwest::{Method, RequestBuilder, Url};

/// The reqwest whose clients these are, for callers depending on another version.
pub use reqwest;

use crate::{
    identity,
    sd::{
        reader::{ServiceDiscovery, ServiceEndpoint},
        writer::{HAND_SCHEME_META, SCHEME_META},
    },
    tls::{self, Files, Stamp},
};

/// A client to the service itself on this host's `port`, and the base URL to join paths to: as
/// `identity` over mutual TLS, asking for its own name, which it admits among its callers, or over
/// plain HTTP without one, as in `ah dev`. Built from the files as they are now, so a caller
/// keeping one across a renewal builds it again.
pub fn own(
    port: u16,
    identity: Option<&Files>,
) -> Result<(reqwest::Client, String), anyhow::Error> {
    match identity {
        Some(files) => Ok((
            tls::client(files, "127.0.0.1")?,
            format!("https://{}:{port}", files.name()?),
        )),
        None => Ok((reqwest::Client::new(), format!("http://127.0.0.1:{port}"))),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no {0} in Consul")]
    NotFound(String),
    #[error("finding {0}")]
    Discovery(String, #[source] anyhow::Error),
    #[error("{0} serves mutual TLS, and this process has no identity")]
    NoIdentity(String),
    #[error("{0} has no role in its meta")]
    NoRole(String),
    #[error("a client with this process's identity")]
    Identity(#[source] anyhow::Error),
    #[error("{0} isn't a URL")]
    Url(String),
    #[error("calling")]
    Request(#[source] reqwest::Error),
}

/// What a client calls.
#[derive(Debug, Clone)]
enum Callee {
    /// A service by its name in Consul, at its port.
    Service(String),
    /// A database's hand, on the database's host at its `hand_port`, serving as the database.
    Hand(String),
}

/// A client of one service, finding an instance for each request.
pub struct Client {
    sd: Arc<ServiceDiscovery>,
    callee: Callee,
    identity: Option<Files>,
    plain: reqwest::Client,
    /// A client per address with the identity's files as they were, made again once they change:
    /// a TLS client dials one address and requires one name.
    tls: Mutex<HashMap<String, (Stamp, reqwest::Client)>>,
}

impl Client {
    /// A client of `service`, as `identity`, this process's: `tls::Files::from_env()` for a
    /// deployed service, None for one without, which calls only services serving plain HTTP.
    pub fn new(sd: Arc<ServiceDiscovery>, service: &str, identity: Option<Files>) -> Self {
        Self::of(sd, Callee::Service(service.to_string()), identity)
    }

    /// A client of `database`'s hand.
    pub fn hand(sd: Arc<ServiceDiscovery>, database: &str, identity: Option<Files>) -> Self {
        Self::of(sd, Callee::Hand(database.to_string()), identity)
    }

    fn of(sd: Arc<ServiceDiscovery>, callee: Callee, identity: Option<Files>) -> Self {
        Client {
            sd,
            callee,
            identity,
            plain: reqwest::Client::new(),
            tls: Mutex::new(HashMap::new()),
        }
    }

    fn name(&self) -> &str {
        match &self.callee {
            Callee::Service(name) => name,
            Callee::Hand(database) => database,
        }
    }

    async fn endpoint(&self) -> Result<ServiceEndpoint, Error> {
        let endpoint = match &self.callee {
            Callee::Service(service) => self.sd.resolve(service).await,
            Callee::Hand(database) => self
                .sd
                .resolve_hand(database)
                .await
                .map_err(|e| Error::Discovery(format!("{database}'s hand"), e))?,
        };
        endpoint.ok_or_else(|| Error::NotFound(self.name().to_string()))
    }

    /// An instance's root URL, `https://service.ant-archive.prod:3255/`, with the client that
    /// reaches it, for a caller building its own paths.
    pub async fn base(&self) -> Result<(reqwest::Client, Url), Error> {
        self.base_of(&self.endpoint().await?)
    }

    /// `endpoint`'s root URL, with the client that reaches it, for a caller that resolves the
    /// instances itself, like one putting a piece on several storage nodes. Over mutual TLS when
    /// typesofants deployed it serving `https`; over its own public TLS at its address when it was
    /// registered by hand serving `https`, like a friend's storage node; over plain HTTP otherwise.
    pub fn base_of(&self, endpoint: &ServiceEndpoint) -> Result<(reqwest::Client, Url), Error> {
        let scheme_meta = match self.callee {
            Callee::Service(_) => SCHEME_META,
            Callee::Hand(_) => HAND_SCHEME_META,
        };
        let https = endpoint.meta.get(scheme_meta).map(String::as_str) == Some("https");
        if !https || !endpoint.deployed() {
            let scheme = if https { "https" } else { "http" };
            let base = format!("{scheme}://{}:{}/", endpoint.address, endpoint.port);
            let url = Url::parse(&base).map_err(|_| Error::Url(base))?;
            return Ok((self.plain.clone(), url));
        }

        let files = self
            .identity
            .as_ref()
            .ok_or_else(|| Error::NoIdentity(self.name().to_string()))?;
        let role = endpoint
            .meta
            .get("role")
            .ok_or_else(|| Error::NoRole(self.name().to_string()))?;
        // The URL names the callee's identity; the client dials its address.
        let name = match &self.callee {
            Callee::Service(service) => identity::server_name(service, &endpoint.node, role),
            Callee::Hand(database) => identity::service_name(database, role),
        };
        let base = format!("https://{name}:{}/", endpoint.port);
        let url = Url::parse(&base).map_err(|_| Error::Url(base))?;
        Ok((self.tls_client(files, &endpoint.address)?, url))
    }

    fn tls_client(&self, files: &Files, address: &str) -> Result<reqwest::Client, Error> {
        let stamp = files.stamp().map_err(Error::Identity)?;
        let mut clients = self.tls.lock().expect("clients poisoned");
        if let Some((built, client)) = clients.get(address) {
            if *built == stamp {
                return Ok(client.clone());
            }
        }
        let client = tls::client(files, address).map_err(Error::Identity)?;
        clients.insert(address.to_string(), (stamp, client.clone()));
        Ok(client)
    }

    /// A request to `path`, like "/print/msg", on an instance.
    pub async fn request(&self, method: Method, path: &str) -> Result<RequestBuilder, Error> {
        let (client, base) = self.base().await?;
        let url = base
            .join(path.trim_start_matches('/'))
            .map_err(|_| Error::Url(path.to_string()))?;
        Ok(client.request(method, url))
    }

    pub async fn get(&self, path: &str) -> Result<RequestBuilder, Error> {
        self.request(Method::GET, path).await
    }

    pub async fn post(&self, path: &str) -> Result<RequestBuilder, Error> {
        self.request(Method::POST, path).await
    }
}
