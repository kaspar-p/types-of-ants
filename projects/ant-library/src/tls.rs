//! Mutual TLS with an identity's files: `cert.pem` (the certificate and the chain to a root),
//! `key.pem` and `roots.pem`, which ant-identity publishes in a service's `tls/` directory as
//! spiffe-helper renews them, and `ah` and ant-zookeeper keep in `secrets/dev/tls/<name>/`. A server presents its certificate
//! and admits only callers its anthill.json's `tls.callers` names; a client presents its own and
//! requires the server's to name who it dialed. Both read the files again once they change.
//! docs/design/2026-12-13-mtls.md, What Rust code does and Authorization.

use std::{
    io::Write,
    net::SocketAddr,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};

use anyhow::Context;
use prometheus_client::encoding::EncodeLabelSet;
use rustls::{
    crypto::CryptoProvider,
    pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer},
    server::WebPkiClientVerifier,
    CertificateError, ClientConfig, RootCertStore, ServerConfig,
};

use crate::metrics::{Counter, Family};

use crate::identity::{CERTIFICATE_FILE, KEY_FILE, ROOTS_FILE, TLS_DIR_VAR};

const FILES: [&str; 3] = [CERTIFICATE_FILE, KEY_FILE, ROOTS_FILE];

/// Names the generation published last, written once its files are all there: what a reader
/// waits on, like consul-template rendering ant-lumberjack's sink.
pub const GENERATION_FILE: &str = "generation";

/// Holds each generation's files, in a directory named for them, never changed once there.
pub const GENERATIONS_DIR: &str = "generations";

/// Links to the generation published last. Each file links through it, so a program that reads
/// them by their old paths reads the new three at once.
const CURRENT_LINK: &str = "current";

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

/// The directory the files resolve into, a generation's, and when each file last changed and its
/// size: a rename over a file changes both, in a directory like `ah`'s that has none.
pub type Stamp = (PathBuf, Vec<(SystemTime, u64)>);

impl Files {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Files { dir: dir.into() }
    }

    /// The service's own, where ant-host-agent's unit points TYPESOFANTS_TLS_DIR, once its files
    /// are written. None for a service without an identity, like a database in `ah dev`, whose
    /// directory is empty.
    pub fn from_env() -> Option<Self> {
        std::env::var_os(TLS_DIR_VAR)
            .map(Files::new)
            .filter(Files::written)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Whether all three files are there, as ant-identity publishes them once the agent issued
    /// the identity its certificate.
    pub fn written(&self) -> bool {
        FILES
            .iter()
            .all(|file| std::fs::metadata(self.path(file)).is_ok_and(|m| m.len() > 0))
    }

    /// Whether ant-identity published them: `generation` names them. Files written in place,
    /// like a host's from before ant-identity, are written but not published.
    pub fn published(&self) -> bool {
        self.path(GENERATION_FILE).exists() && self.written()
    }

    /// The files as they are now, in the directory `cert.pem` resolves into: a generation, which
    /// never changes, so they're read from one issuance even while the next is published.
    pub fn resolved(&self) -> Result<Files, anyhow::Error> {
        let path = self.path(CERTIFICATE_FILE);
        let real = std::fs::canonicalize(&path).with_context(|| format!("{}", path.display()))?;
        let dir = real
            .parent()
            .with_context(|| format!("{} has no directory", real.display()))?;
        Ok(Files::new(dir))
    }

    fn path(&self, file: &str) -> PathBuf {
        self.dir.join(file)
    }

    /// Changes whenever new files are published.
    pub fn stamp(&self) -> Result<Stamp, anyhow::Error> {
        let files = self.resolved()?;
        let changes = FILES
            .iter()
            .map(|file| {
                let path = files.path(file);
                let metadata =
                    std::fs::metadata(&path).with_context(|| format!("{}", path.display()))?;
                Ok((metadata.modified()?, metadata.len()))
            })
            .collect::<Result<_, anyhow::Error>>()?;
        Ok((files.dir, changes))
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

/// Publishes the identity's files in `from`, as spiffe-helper writes them one at a time, into
/// `to` all at once: copied into a new generation, then linked from the files' paths, then named
/// in `generation`. A reader of either never mixes two issuances' files. Keeps the generation
/// before, which a reader may still be reading, and removes older ones. False when `to` already
/// has these files, as when spiffe-helper starts again with the same certificate.
pub fn publish(from: &Path, to: &Path) -> Result<bool, anyhow::Error> {
    let mut hash = <sha2::Sha256 as sha2::Digest>::new();
    let mut files = Vec::new();
    for file in FILES {
        let path = from.join(file);
        let content =
            std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        anyhow::ensure!(!content.is_empty(), "{} is empty", path.display());
        let mode = std::fs::metadata(&path)?.permissions().mode();
        sha2::Digest::update(&mut hash, (content.len() as u64).to_be_bytes());
        sha2::Digest::update(&mut hash, &content);
        files.push((file, content, mode));
    }
    let name: String = sha2::Digest::finalize(hash)[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();

    let generations = to.join(GENERATIONS_DIR);
    std::fs::create_dir_all(&generations)
        .with_context(|| format!("creating {}", generations.display()))?;
    let generation = generations.join(&name);
    if !generation.exists() {
        let new = generations.join(format!(".{name}.new"));
        remove_dir(&new)?;
        std::fs::create_dir(&new).with_context(|| format!("creating {}", new.display()))?;
        for (file, content, mode) in &files {
            let path = new.join(file);
            let mut out = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .with_context(|| format!("creating {}", path.display()))?;
            out.set_permissions(std::fs::Permissions::from_mode(*mode))?;
            out.write_all(content)
                .and_then(|()| out.sync_all())
                .with_context(|| format!("writing {}", path.display()))?;
        }
        rename(&new, &generation)?;
        sync_dir(&generations)?;
    }

    let current = Path::new(GENERATIONS_DIR).join(&name);
    link(to, CURRENT_LINK, &current)?;
    for file in FILES {
        link(to, file, &Path::new(CURRENT_LINK).join(file))?;
    }
    let marker = to.join(GENERATION_FILE);
    let published = std::fs::read_to_string(&marker).ok();
    let changed = published.as_deref().map(str::trim) != Some(name.as_str());
    if changed {
        let new = to.join(format!(".{GENERATION_FILE}.new"));
        std::fs::write(&new, format!("{name}\n"))
            .and_then(|()| std::fs::File::open(&new)?.sync_all())
            .with_context(|| format!("writing {}", new.display()))?;
        rename(&new, &marker)?;
    }
    sync_dir(to)?;

    // The newest other generation is the one before; any older, or half-written, goes.
    let mut others = Vec::new();
    for entry in std::fs::read_dir(&generations)? {
        let entry = entry?;
        if entry.file_name() != name.as_str() {
            others.push((entry.metadata()?.modified()?, entry.path()));
        }
    }
    others.sort();
    let before = others
        .iter()
        .rev()
        .find(|(_, path)| {
            !path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .map(|(_, path)| path.clone());
    for (_, path) in others {
        if Some(&path) != before.as_ref() {
            remove_dir(&path)?;
        }
    }
    Ok(changed)
}

/// Points `name` in `dir` at `target`, relative to `dir`, so it resolves the same in a container
/// that mounts `dir` elsewhere. A new link renamed over the old, or over a file.
fn link(dir: &Path, name: &str, target: &Path) -> Result<(), anyhow::Error> {
    let path = dir.join(name);
    if std::fs::read_link(&path).is_ok_and(|now| now == target) {
        return Ok(());
    }
    let new = dir.join(format!(".{name}.new"));
    let _ = std::fs::remove_file(&new);
    std::os::unix::fs::symlink(target, &new)
        .with_context(|| format!("linking {} to {}", new.display(), target.display()))?;
    rename(&new, &path)
}

fn rename(from: &Path, to: &Path) -> Result<(), anyhow::Error> {
    std::fs::rename(from, to)
        .with_context(|| format!("renaming {} to {}", from.display(), to.display()))
}

/// Removes a directory and what's in it. Already gone is fine.
fn remove_dir(path: &Path) -> Result<(), anyhow::Error> {
    match std::fs::remove_dir_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", path.display()))
        }
        _ => Ok(()),
    }
}

/// Makes the renames in `dir` survive a power cut.
fn sync_dir(dir: &Path) -> Result<(), anyhow::Error> {
    std::fs::File::open(dir)
        .and_then(|dir| dir.sync_all())
        .with_context(|| format!("syncing {}", dir.display()))
}

/// The dotted name a certificate carries, its first DNS name.
pub fn name_of(certificate: &CertificateDer) -> Option<String> {
    let x509 = openssl::x509::X509::from_der(certificate).ok()?;
    x509.subject_alt_names()?
        .iter()
        .find_map(|name| name.dnsname().map(str::to_string))
}

/// Who a certificate is: its dotted name, or its SPIFFE ID for one without, like a SPIRE agent's.
pub fn identity_of(certificate: &CertificateDer) -> Option<String> {
    name_of(certificate).or_else(|| {
        let x509 = openssl::x509::X509::from_der(certificate).ok()?;
        x509.subject_alt_names()?
            .iter()
            .find_map(|name| name.uri().map(str::to_string))
    })
}

/// When a certificate was issued and when it expires, as Unix timestamps.
pub fn validity(certificate: &CertificateDer) -> Option<(i64, i64)> {
    let x509 = openssl::x509::X509::from_der(certificate).ok()?;
    let epoch = openssl::asn1::Asn1Time::from_unix(0).ok()?;
    let unix = |time: &openssl::asn1::Asn1TimeRef| {
        let diff = epoch.diff(time).ok()?;
        Some(i64::from(diff.days) * 86_400 + i64::from(diff.secs))
    };
    Some((unix(x509.not_before())?, unix(x509.not_after())?))
}

/// A certificate's SHA-256, in hex, what tells two roots apart.
pub fn fingerprint(certificate: &CertificateDer) -> String {
    openssl::sha::sha256(certificate)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Who a server admits: its anthill.json's `tls.callers`, in its own role.
#[derive(Debug, Clone)]
pub struct Callers {
    /// Each entry, with the role it admits names in.
    entries: Vec<(String, String)>,
}

impl Callers {
    /// `role` is the server's Consul `Meta.role`: prod, beta, dev or infra.
    pub fn new(entries: Vec<String>, role: &str) -> Self {
        Callers {
            entries: entries
                .into_iter()
                .map(|entry| (entry, role.to_string()))
                .collect(),
        }
    }

    /// Admits whom either admits, each in its own role: a port that's a project's and its metrics
    /// port, like ant-bouncer's in front of one.
    pub fn or(mut self, other: Callers) -> Self {
        self.entries.extend(other.entries);
        self
    }

    pub fn admits(&self, name: &str) -> bool {
        self.entries
            .iter()
            .any(|(entry, role)| admits(entry, role, name))
    }
}

/// An entry names a project, admitted in the server's own role or as infra, so one manifest
/// serves prod and beta. `service.<project>.*` admits each of a project's services so too,
/// `user.<name>` that person, the same in every environment, and `user.*` every person.
fn admits(entry: &str, role: &str, name: &str) -> bool {
    if is_person(entry) {
        return entry == name;
    }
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

/// Whether an entry is one person, `user.<name>`.
fn is_person(entry: &str) -> bool {
    entry
        .strip_prefix("user.")
        .is_some_and(|name| !name.is_empty() && name != "*" && !name.contains('.'))
}

/// Every name an entry admits, for a server that must name each one, like a database its roles
/// or Prometheus its allowlist: the project's in the server's role and as infra, or the person's,
/// as `admits` admits them. None for an entry admitting names it can't list,
/// `service.<project>.*` or `user.*`.
pub fn names(entry: &str, role: &str) -> Option<Vec<String>> {
    if entry.ends_with(".*") {
        return None;
    }
    if is_person(entry) {
        return Some(vec![entry.to_string()]);
    }
    Some(vec![format!("{entry}.{role}"), format!("{entry}.infra")])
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

/// A service's server side as `identity`, from its installation `dir`: its anthill.json's callers
/// in its role. None, serving plain HTTP, for a service without an identity, as in `ah dev`, or
/// whose identity is only for its own calls, without callers.
pub fn serving_in(dir: &Path, identity: Option<Files>) -> Result<Option<Mtls>, anyhow::Error> {
    let Some(files) = identity else {
        return Ok(None);
    };
    let path = dir.join("anthill.json");
    let manifest = anthill_manifest::AnthillManifest::from_file(&path)
        .with_context(|| format!("reading {}", path.display()))?;
    if !manifest.tls.as_ref().is_some_and(|tls| tls.serves()) {
        return Ok(None);
    }
    mtls_of(&manifest, files).map(Some)
}

/// The running service's server side with `files`, its callers from its installation's
/// anthill.json, its working directory.
pub fn serving_as(files: Files) -> Result<Mtls, anyhow::Error> {
    let path = std::env::current_dir()?.join("anthill.json");
    let manifest = anthill_manifest::AnthillManifest::from_file(&path)
        .with_context(|| format!("reading {}", path.display()))?;
    mtls_of(&manifest, files)
}

fn mtls_of(
    manifest: &anthill_manifest::AnthillManifest,
    files: Files,
) -> Result<Mtls, anyhow::Error> {
    let tls = manifest
        .tls
        .as_ref()
        .with_context(|| format!("{} has no tls", manifest.project))?;
    Ok(Mtls::new(
        &manifest.project,
        files,
        Callers::new(tls.callers.clone(), role_of(manifest)?.as_str()),
    ))
}

/// The role the running process of `manifest`'s project serves: infra for global
/// infrastructure, else the environment it was deployed for.
pub fn role_of(
    manifest: &anthill_manifest::AnthillManifest,
) -> Result<crate::sd::Role, anyhow::Error> {
    Ok(match manifest.cluster {
        anthill_manifest::AnthillCluster::GlobalInfrastructure => crate::sd::Role::Infra,
        anthill_manifest::AnthillCluster::IsolatedEnvironment => crate::sd::Role::from_env()?,
    })
}

/// A server's side: its certificate, who it admits, and the service its refusals count for.
pub struct Mtls {
    service: String,
    config: Reloading<Arc<ServerConfig>>,
    callers: Callers,
}

impl Mtls {
    pub fn new(service: &str, files: Files, callers: Callers) -> Self {
        Mtls {
            service: service.to_string(),
            config: Reloading::new(files, server_config),
            callers,
        }
    }

    pub fn service(&self) -> &str {
        &self.service
    }

    /// The config for the next handshake, with the files as they are now.
    pub fn config(&self) -> Result<Arc<ServerConfig>, anyhow::Error> {
        self.config.current()
    }

    pub fn callers(&self) -> &Callers {
        &self.callers
    }
}

/// Refusals, counted for the process, served by [`crate::metrics::Telemetry`] as `ant_tls_*`
/// beside every service's own metrics, so one query covers every service.
#[derive(Clone, Debug, Default)]
pub struct TlsMetrics {
    /// Handshakes refused, by the serving service and why.
    pub handshake_failures: Family<Failure, Counter>,
    /// Callers whose handshake passed but whom `tls.callers` doesn't name, answered 403.
    pub denied: Family<Denied, Counter>,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct Failure {
    pub service: String,
    pub reason: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
pub struct Denied {
    pub service: String,
    pub caller: String,
}

pub fn metrics() -> &'static TlsMetrics {
    static METRICS: OnceLock<TlsMetrics> = OnceLock::new();
    METRICS.get_or_init(TlsMetrics::default)
}

/// Why a handshake failed, as `ant_tls_handshake_failures_total`'s `reason`: the design's
/// `no_client_cert`, `unknown_ca`, `expired` and `wrong_name`, and `not_tls` for a plaintext
/// caller, `client_refused` for a caller that refused this server's certificate, and `other`.
pub fn reason(e: &std::io::Error) -> &'static str {
    let Some(e) = e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()) else {
        return "other";
    };
    match e {
        rustls::Error::NoCertificatesPresented => "no_client_cert",
        rustls::Error::InvalidCertificate(
            CertificateError::UnknownIssuer | CertificateError::BadSignature,
        ) => "unknown_ca",
        rustls::Error::InvalidCertificate(
            CertificateError::Expired
            | CertificateError::ExpiredContext { .. }
            | CertificateError::NotValidYet
            | CertificateError::NotValidYetContext { .. },
        ) => "expired",
        rustls::Error::InvalidCertificate(
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
        ) => "wrong_name",
        rustls::Error::InvalidMessage(_) | rustls::Error::InappropriateMessage { .. } => "not_tls",
        rustls::Error::AlertReceived(_) => "client_refused",
        _ => "other",
    }
}

/// Refuses a handshake without a client certificate from the roots.
fn server_config(files: &Files) -> Result<Arc<ServerConfig>, anyhow::Error> {
    let files = files.resolved()?;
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

/// A Postgres client presenting the identity's certificate and trusting only its roots, built
/// again once the files change. tokio-postgres checks the server's certificate against the
/// connection's `host`, so a client names the database there and dials its `hostaddr`.
pub struct PostgresClient {
    config: Reloading<ClientConfig>,
}

impl PostgresClient {
    pub fn new(files: Files) -> Self {
        PostgresClient {
            config: Reloading::new(files, postgres_config),
        }
    }

    pub fn connector(&self) -> Result<tokio_postgres_rustls::MakeRustlsConnect, anyhow::Error> {
        Ok(tokio_postgres_rustls::MakeRustlsConnect::new(
            self.config.current()?,
        ))
    }
}

fn postgres_config(files: &Files) -> Result<ClientConfig, anyhow::Error> {
    let files = files.resolved()?;
    ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()?
        .with_root_certificates(files.roots()?)
        .with_client_auth_cert(files.chain()?, files.key()?)
        .context("the client's certificate and key")
}

/// A client presenting the identity's certificate, trusting only its roots, that dials
/// `https://<name>:<port>` at `address`, a host's name or an IP, looked up at each connection, and
/// requires the server's certificate to name `<name>`, like machine.antworker001: an address can
/// lie, a certificate can't.
pub fn client(files: &Files, address: &str) -> Result<reqwest::Client, anyhow::Error> {
    let files = files.resolved()?;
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

/// A client presenting the identity's certificate to servers with public certificates, like
/// ant-gateway's internal routes, which ask for one and check its name.
pub fn public_client(files: &Files) -> Result<reqwest::Client, anyhow::Error> {
    let files = files.resolved()?;
    let mut pem = std::fs::read(files.dir().join(CERTIFICATE_FILE))?;
    pem.extend(std::fs::read(files.dir().join(KEY_FILE))?);
    reqwest::Client::builder()
        .use_rustls_tls()
        .identity(reqwest::Identity::from_pem(&pem).context("the certificate and key")?)
        .build()
        .context("building the client")
}

/// The certificate the server at `address` presents, read in a handshake as the identity's
/// `files`, whatever it is: it's read to compare with the server's files, not to trust.
pub async fn served(
    files: &Files,
    address: SocketAddr,
) -> Result<CertificateDer<'static>, anyhow::Error> {
    let files = files.resolved()?;
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Reading(provider())))
        .with_client_auth_cert(files.chain()?, files.key()?)
        .context("the client's certificate and key")?;
    let stream = tokio::net::TcpStream::connect(address)
        .await
        .with_context(|| format!("connecting to {address}"))?;
    let name = rustls::pki_types::ServerName::IpAddress(address.ip().into());
    let stream = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, stream),
    )
    .await
    .with_context(|| format!("{address}'s handshake took over 10 seconds"))?
    .with_context(|| format!("the handshake with {address}"))?;
    stream
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|chain| chain.first())
        .map(|certificate| certificate.clone().into_owned())
        .with_context(|| format!("{address} presented no certificate"))
}

/// Accepts any server's certificate, checking only its handshake signatures, for [`served`].
#[derive(Debug)]
struct Reading(Arc<CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for Reading {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            certificate,
            signature,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            certificate,
            signature,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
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
    use super::{names, Callers};

    /// A database names each of its callers' roles, the names a server admits.
    #[test]
    fn names_are_every_name_an_entry_admits() {
        let names = names("service.ant-on-the-web", "beta").unwrap();
        let callers = callers(&["service.ant-on-the-web"], "beta");

        assert_eq!(
            names,
            [
                "service.ant-on-the-web.beta".to_string(),
                "service.ant-on-the-web.infra".to_string()
            ]
        );
        assert!(names.iter().all(|name| callers.admits(name)));
    }

    /// A person has one name in every environment, like Prometheus's allowlist must list.
    #[test]
    fn names_of_a_person_are_their_name() {
        let names = names("user.kasparpoland", "prod").unwrap();

        assert_eq!(names, ["user.kasparpoland".to_string()]);
        assert!(names
            .iter()
            .all(|name| callers(&["user.kasparpoland"], "prod").admits(name)));
    }

    #[test]
    fn names_of_an_entry_admitting_many_are_none() {
        assert_eq!(names("service.ant-archive.*", "prod"), None);
        assert_eq!(names("user.*", "prod"), None);
    }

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
    fn a_person_is_admitted_by_their_name_alone() {
        let callers = callers(&["user.kasparpoland"], "prod");

        assert!(callers.admits("user.kasparpoland"));
        assert!(!callers.admits("user.kaspar"));
        assert!(!callers.admits("user.kasparpoland.prod"));
        assert!(!callers.admits("service.kasparpoland.prod"));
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
