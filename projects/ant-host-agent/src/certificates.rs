//! Every certificate on the host, as ops reads them: each identity's files, the SPIRE agent's own,
//! what each service with an identity serves on its port, and the roots the host holds. Read
//! each minute rather than on a scrape, since reading what's served is a handshake per service.
//! docs/design/2026-12-13-mtls.md, Observability.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use ant_library::{
    identity::{self, CERTIFICATE_FILE, ROOTS_FILE},
    tls::{self, Files},
};
use anthill_manifest::AnthillManifest;
use base64::Engine;
use prometheus_client::{
    collector::Collector,
    encoding::{DescriptorEncoder, EncodeMetric},
    metrics::{gauge::ConstGauge, MetricType},
};
use rustls::pki_types::{pem::PemObject, CertificateDer};
use tracing::debug;

/// One certificate: who it names, the service whose it is, and where it was read.
#[derive(Debug, Clone)]
struct Certificate {
    identity: String,
    service: String,
    /// `file` for what's on disk, `served` for what the service presents.
    source: &'static str,
    issued: i64,
    expires: i64,
}

#[derive(Debug, Default)]
struct Read {
    certificates: Vec<Certificate>,
    /// Each root's fingerprint and when it expires, once each.
    roots: Vec<(String, i64)>,
}

#[derive(Debug, Clone)]
pub struct Certificates {
    credstore_dir: PathBuf,
    install_root_dir: PathBuf,
    /// spire-agent's `agent-data.json`, which holds its own certificate as `svid`.
    agent_data: PathBuf,
    read: Arc<Mutex<Read>>,
}

impl Certificates {
    pub fn new(credstore_dir: PathBuf, install_root_dir: PathBuf, agent_data: PathBuf) -> Self {
        Certificates {
            credstore_dir,
            install_root_dir,
            agent_data,
            read: Arc::new(Mutex::new(Read::default())),
        }
    }

    /// Read every certificate again, replacing what was read before.
    pub async fn refresh(&self) {
        let mut read = files(&self.credstore_dir);
        if let Some(agent) = agent_certificate(&self.agent_data) {
            read.certificates.extend(certificate(
                &agent,
                identity::NOTARY_AGENT_SERVICE_ID,
                "file",
            ));
        }
        let own = Files::new(
            self.credstore_dir
                .join(identity::MACHINE_SERVICE_ID)
                .join("tls"),
        );
        if own.written() {
            read.certificates
                .extend(served(&own, &self.install_root_dir).await);
        }
        *self.read.lock().expect("certificates poisoned") = read;
    }

    /// Refresh each minute, from now on.
    pub fn spawn(self) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut every = tokio::time::interval(Duration::from_secs(60));
            loop {
                every.tick().await;
                self.refresh().await;
            }
        })
    }
}

fn certificate(der: &CertificateDer, service: &str, source: &'static str) -> Option<Certificate> {
    let (issued, expires) = tls::validity(der)?;
    Some(Certificate {
        identity: tls::identity_of(der)?,
        service: service.to_string(),
        source,
        issued,
        expires,
    })
}

/// Each service's `tls/` files under the credstore, and the roots among them.
fn files(credstore_dir: &Path) -> Read {
    let mut read = Read::default();
    let Ok(entries) = std::fs::read_dir(credstore_dir) else {
        return read;
    };
    for entry in entries.flatten() {
        let service = entry.file_name().to_string_lossy().to_string();
        let tls_dir = entry.path().join("tls");
        let leaf = CertificateDer::pem_file_iter(tls_dir.join(CERTIFICATE_FILE))
            .ok()
            .and_then(|mut chain| chain.next())
            .and_then(Result::ok);
        if let Some(leaf) = leaf {
            read.certificates
                .extend(certificate(&leaf, &service, "file"));
        }
        let Ok(roots) = CertificateDer::pem_file_iter(tls_dir.join(ROOTS_FILE)) else {
            continue;
        };
        for root in roots.flatten() {
            let fingerprint = tls::fingerprint(&root);
            if read.roots.iter().any(|(seen, _)| *seen == fingerprint) {
                continue;
            }
            if let Some((_, expires)) = tls::validity(&root) {
                read.roots.push((fingerprint, expires));
            }
        }
    }
    read
}

/// spire-agent's own certificate, the first of `svid` in its `agent-data.json`: each a PEM
/// certificate, base64 in the JSON (spire 1.16.0's `pkg/agent/storage/storage.go`).
fn agent_certificate(agent_data: &Path) -> Option<CertificateDer<'static>> {
    let data: serde_json::Value = serde_json::from_slice(&std::fs::read(agent_data).ok()?).ok()?;
    let leaf = data.get("svid")?.as_array()?.first()?.as_str()?;
    let pem = base64::engine::general_purpose::STANDARD
        .decode(leaf)
        .ok()?;
    CertificateDer::from_pem_slice(&pem).ok()
}

/// Where a service serves mutual TLS as its identity: ant-bouncer's port, or its primary port when
/// it serves that itself.
fn serving_port(manifest: &AnthillManifest) -> Option<u16> {
    match manifest.ports.as_ref()?.bouncer.as_ref() {
        Some(bouncer) => Some(bouncer.port),
        None => manifest
            .primary_endpoint()
            .and_then(|(port, tls)| tls.then_some(port)),
    }
}

/// What each installed service serving mutual TLS presents, dialed as `own`.
async fn served(own: &Files, install_root_dir: &Path) -> Vec<Certificate> {
    let mut certificates = Vec::new();
    let Ok(entries) = std::fs::read_dir(install_root_dir) else {
        return certificates;
    };
    for entry in entries.flatten() {
        let service = entry.file_name().to_string_lossy().to_string();
        let Ok(manifest) =
            AnthillManifest::from_file(&entry.path().join("current").join("anthill.json"))
        else {
            continue;
        };
        let Some(port) = serving_port(&manifest) else {
            continue;
        };
        match tls::served(own, SocketAddr::from(([127, 0, 0, 1], port))).await {
            Ok(der) => certificates.extend(certificate(&der, &service, "served")),
            Err(e) => debug!("reading what {service} serves on {port}: {e:#}"),
        }
    }
    certificates
}

impl Collector for Certificates {
    fn encode(&self, mut encoder: DescriptorEncoder) -> Result<(), std::fmt::Error> {
        let read = self.read.lock().expect("certificates poisoned");
        for (name, help, value) in [
            (
                "tls_certificate_expiry_timestamp_seconds",
                "When each certificate on the host expires, by who it names, whose it is and whether it was read from its files or from what its service serves.",
                (|c: &Certificate| c.expires) as fn(&Certificate) -> i64,
            ),
            (
                "tls_certificate_issued_timestamp_seconds",
                "When each certificate on the host was issued, by who it names, whose it is and whether it was read from its files or from what its service serves.",
                |c: &Certificate| c.issued,
            ),
        ] {
            let mut family = encoder.encode_descriptor(name, help, None, MetricType::Gauge)?;
            for c in &read.certificates {
                ConstGauge::new(value(c)).encode(family.encode_family(&[
                    ("identity", c.identity.as_str()),
                    ("service", c.service.as_str()),
                    ("source", c.source),
                ])?)?;
            }
        }
        let mut roots = encoder.encode_descriptor(
            "tls_roots",
            "When each root the host's identities trust expires, by its SHA-256.",
            None,
            MetricType::Gauge,
        )?;
        for (fingerprint, expires) in &read.roots {
            ConstGauge::new(*expires)
                .encode(roots.encode_family(&[("fingerprint", fingerprint.as_str())])?)?;
        }
        Ok(())
    }
}
