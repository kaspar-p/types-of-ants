//! Mutual TLS with an identity's files: `cert.pem` (the certificate and the chain to a root),
//! `key.pem` and `roots.pem`, which spiffe-helper keeps current in a service's `tls/` directory
//! and `ah` and ant-zookeeper keep in `secrets/dev/tls/<name>/`. A server presents its certificate
//! and admits only callers its anthill.json's `tls.callers` names; a client presents its own and
//! requires the server's to name who it dialed. Both read the files again once they change.
//! docs/design/2026-12-13-mtls.md, What Rust code does and Authorization.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};

use anyhow::Context;
use rustls::{
    crypto::CryptoProvider,
    pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer},
    server::WebPkiClientVerifier,
    ClientConfig, RootCertStore, ServerConfig,
};

use crate::identity::{CERTIFICATE_FILE, KEY_FILE, ROOTS_FILE, TLS_DIR_VAR};

/// Who called, the dotted name its certificate carries, in each admitted request's extensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller(pub String);

/// aws-lc, named: rustls is built with both ring and aws-lc here, so it picks no default itself.
/// ring's has no post-quantum key exchange.
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// An identity's directory of files.
#[derive(Debug, Clone)]
pub struct Files {
    dir: PathBuf,
}

/// When each file last changed, and its size: a rename over a file changes both.
type Stamp = Vec<(SystemTime, u64)>;

impl Files {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Files { dir: dir.into() }
    }

    /// The service's own, where ant-host-agent's unit points TYPESOFANTS_TLS_DIR. None for a
    /// service without an identity.
    pub fn from_env() -> Option<Self> {
        std::env::var_os(TLS_DIR_VAR).map(Files::new)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Whether all three files are there, as spiffe-helper writes them once the agent issued the
    /// identity its certificate.
    pub fn written(&self) -> bool {
        [CERTIFICATE_FILE, KEY_FILE, ROOTS_FILE]
            .iter()
            .all(|file| std::fs::metadata(self.path(file)).is_ok_and(|m| m.len() > 0))
    }

    fn path(&self, file: &str) -> PathBuf {
        self.dir.join(file)
    }

    fn stamp(&self) -> Result<Stamp, anyhow::Error> {
        [CERTIFICATE_FILE, KEY_FILE, ROOTS_FILE]
            .iter()
            .map(|file| {
                let path = self.path(file);
                let metadata =
                    std::fs::metadata(&path).with_context(|| format!("{}", path.display()))?;
                Ok((metadata.modified()?, metadata.len()))
            })
            .collect()
    }

    fn chain(&self) -> Result<Vec<CertificateDer<'static>>, anyhow::Error> {
        let path = self.path(CERTIFICATE_FILE);
        let chain = CertificateDer::pem_file_iter(&path)
            .with_context(|| format!("reading {}", path.display()))?
            .collect::<Result<Vec<_>, _>>()
            .with_context(|| format!("reading {}", path.display()))?;
        anyhow::ensure!(!chain.is_empty(), "{} holds no certificate", path.display());
        Ok(chain)
    }

    fn key(&self) -> Result<PrivateKeyDer<'static>, anyhow::Error> {
        let path = self.path(KEY_FILE);
        PrivateKeyDer::from_pem_file(&path).with_context(|| format!("reading {}", path.display()))
    }

    fn roots(&self) -> Result<RootCertStore, anyhow::Error> {
        let path = self.path(ROOTS_FILE);
        let mut roots = RootCertStore::empty();
        for root in CertificateDer::pem_file_iter(&path)
            .with_context(|| format!("reading {}", path.display()))?
        {
            roots
                .add(root.with_context(|| format!("reading {}", path.display()))?)
                .with_context(|| format!("a root in {}", path.display()))?;
        }
        anyhow::ensure!(!roots.is_empty(), "{} holds no root", path.display());
        Ok(roots)
    }

    /// The name this identity's certificate carries.
    pub fn name(&self) -> Result<String, anyhow::Error> {
        let chain = self.chain()?;
        name_of(&chain[0])
            .with_context(|| format!("{} names no one", self.path(CERTIFICATE_FILE).display()))
    }
}

/// The dotted name a certificate carries, its first DNS name.
pub fn name_of(certificate: &CertificateDer) -> Option<String> {
    let x509 = openssl::x509::X509::from_der(certificate).ok()?;
    x509.subject_alt_names()?
        .iter()
        .find_map(|name| name.dnsname().map(str::to_string))
}

/// Who a server admits: its anthill.json's `tls.callers`, in its own role.
#[derive(Debug, Clone)]
pub struct Callers {
    entries: Vec<String>,
    role: String,
}

impl Callers {
    /// `role` is the server's Consul `Meta.role`: prod, beta, dev or infra.
    pub fn new(entries: Vec<String>, role: &str) -> Self {
        Callers {
            entries,
            role: role.to_string(),
        }
    }

    pub fn admits(&self, name: &str) -> bool {
        self.entries
            .iter()
            .any(|entry| admits(entry, &self.role, name))
    }
}

/// An entry names a project, admitted in the server's own role or as infra, so one manifest
/// serves prod and beta. `service.<project>.*` admits each of a project's services so too, and
/// `user.*` every person.
fn admits(entry: &str, role: &str, name: &str) -> bool {
    let in_role = |last: &str| last == role || last == "infra";
    match entry.strip_suffix(".*") {
        Some(prefix) => {
            let Some(rest) = name
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_prefix('.'))
            else {
                return false;
            };
            match prefix.starts_with("service.") {
                true => rest.rsplit('.').next().is_some_and(in_role),
                false => !rest.is_empty() && !rest.contains('.'),
            }
        }
        None => name
            .strip_prefix(entry)
            .and_then(|rest| rest.strip_prefix('.'))
            .is_some_and(|last| !last.contains('.') && in_role(last)),
    }
}

/// Something built from an identity's files, built again once they change.
struct Reloading<T: Clone> {
    files: Files,
    build: fn(&Files) -> Result<T, anyhow::Error>,
    built: Mutex<Option<(Stamp, T)>>,
}

impl<T: Clone> Reloading<T> {
    fn new(files: Files, build: fn(&Files) -> Result<T, anyhow::Error>) -> Self {
        Reloading {
            files,
            build,
            built: Mutex::new(None),
        }
    }

    fn current(&self) -> Result<T, anyhow::Error> {
        let stamp = self.files.stamp()?;
        let mut built = self.built.lock().expect("reloading poisoned");
        if let Some((built_stamp, value)) = built.as_ref() {
            if *built_stamp == stamp {
                return Ok(value.clone());
            }
        }
        let value = (self.build)(&self.files)?;
        *built = Some((stamp, value.clone()));
        Ok(value)
    }
}

/// The running service's own server side, from its installation, its working directory: its
/// `tls/` files, and its anthill.json's callers in its role. None for a service without an
/// identity, which serves plain HTTP.
pub fn serving() -> Result<Option<Mtls>, anyhow::Error> {
    let Some(files) = Files::from_env() else {
        return Ok(None);
    };
    let path = std::env::current_dir()?.join("anthill.json");
    let manifest = anthill_manifest::AnthillManifest::from_file(&path)
        .with_context(|| format!("reading {}", path.display()))?;
    let tls = manifest
        .tls
        .as_ref()
        .with_context(|| format!("{TLS_DIR_VAR} is set, but {} has no tls", path.display()))?;
    let role = match manifest.cluster {
        anthill_manifest::AnthillCluster::GlobalInfrastructure => crate::sd::Role::Infra,
        anthill_manifest::AnthillCluster::IsolatedEnvironment => crate::sd::Role::from_env()?,
    };
    Ok(Some(Mtls::new(
        files,
        Callers::new(tls.callers.clone(), role.as_str()),
    )))
}

/// A server's side: its certificate, and who it admits.
pub struct Mtls {
    config: Reloading<Arc<ServerConfig>>,
    callers: Callers,
}

impl Mtls {
    pub fn new(files: Files, callers: Callers) -> Self {
        Mtls {
            config: Reloading::new(files, server_config),
            callers,
        }
    }

    /// The config for the next handshake, with the files as they are now.
    pub fn config(&self) -> Result<Arc<ServerConfig>, anyhow::Error> {
        self.config.current()
    }

    pub fn callers(&self) -> &Callers {
        &self.callers
    }
}

/// Refuses a handshake without a client certificate from the roots.
fn server_config(files: &Files) -> Result<Arc<ServerConfig>, anyhow::Error> {
    let verifier =
        WebPkiClientVerifier::builder_with_provider(Arc::new(files.roots()?), provider())
            .build()
            .context("the client verifier")?;
    let mut config = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()?
        .with_client_cert_verifier(verifier)
        .with_single_cert(files.chain()?, files.key()?)
        .context("the server's certificate and key")?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// A client presenting the identity's certificate, trusting only its roots, that dials
/// `https://<name>:<port>` at `address`, a host's name or an IP, looked up at each connection, and
/// requires the server's certificate to name `<name>`, like machine.antworker001: an address can
/// lie, a certificate can't.
pub fn client(files: &Files, address: &str) -> Result<reqwest::Client, anyhow::Error> {
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()?
        .with_root_certificates(files.roots()?)
        .with_client_auth_cert(files.chain()?, files.key()?)
        .context("the client's certificate and key")?;
    reqwest::Client::builder()
        .use_preconfigured_tls(config)
        .dns_resolver(Arc::new(At(address.to_string())))
        // It dials the one address itself: a proxy would be another server, never the identity.
        .no_proxy()
        .build()
        .context("building the client")
}

/// Resolves every name to one address's: a server's identity, like machine.antworker001, is a
/// name in its certificate, not in DNS.
struct At(String);

impl reqwest::dns::Resolve for At {
    fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let address = self.0.clone();
        Box::pin(async move {
            // Port 0: the connector puts the URL's port on each address.
            let addresses: Vec<SocketAddr> = tokio::net::lookup_host((address.as_str(), 0))
                .await?
                .collect();
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

#[cfg(test)]
mod test {
    use super::Callers;

    fn callers(entries: &[&str], role: &str) -> Callers {
        Callers::new(entries.iter().map(|e| e.to_string()).collect(), role)
    }

    #[test]
    fn a_project_is_admitted_in_the_servers_role_or_as_infra() {
        let callers = callers(&["service.ant-on-the-web"], "prod");

        assert!(callers.admits("service.ant-on-the-web.prod"));
        assert!(callers.admits("service.ant-on-the-web.infra"));
        assert!(!callers.admits("service.ant-on-the-web.beta"));
        assert!(!callers.admits("service.ant-on-the-web"));
        assert!(!callers.admits("service.ant-on-the-web-fe.prod"));
        assert!(!callers.admits("service.ant-on-the-web.api.prod"));
    }

    #[test]
    fn a_projects_services_are_admitted_in_the_servers_role_or_as_infra() {
        let callers = callers(&["service.ant-archive.*"], "beta");

        assert!(callers.admits("service.ant-archive.storage.beta"));
        assert!(callers.admits("service.ant-archive.infra"));
        assert!(!callers.admits("service.ant-archive.storage.prod"));
        assert!(!callers.admits("service.ant-archive-db.beta"));
    }

    #[test]
    fn every_person_is_admitted_by_user_star() {
        let callers = callers(&["user.*"], "infra");

        assert!(callers.admits("user.kaspar"));
        assert!(!callers.admits("user."));
        assert!(!callers.admits("user.kaspar.prod"));
        assert!(!callers.admits("machine.antworker004"));
    }
}
