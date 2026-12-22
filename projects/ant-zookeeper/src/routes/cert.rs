use std::{
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

use chrono::{DateTime, Utc};

use acme_lib::{persist::FilePersist, Directory};
use ant_library::routes::Routes;
use axum::{extract::State, response::IntoResponse, routing::post, Json};
use http::StatusCode;
use rsa::{pkcs1::EncodeRsaPrivateKey, RsaPrivateKey};
use serde::{Deserialize, Serialize};
use tokio::{fs::create_dir_all, time::sleep};
use tracing::{debug, info, warn};

use ant_library::services::Services;

use crate::{
    err::AntZookeeperError, event_loop::routes::gateway_hosts, fs::secret_file_path,
    state::AntZookeeperState,
};

/// The gateway's certificate, one for every name it serves, renewed automatically.
pub const GATEWAY_CERTIFICATE_DOMAINS: [&str; 3] = [
    "typesofants.org",
    "*.typesofants.org",
    "*.beta.typesofants.org",
];

/// The environments whose gateway serves the certificate, by where services.json runs ant-gateway:
/// prod's, the one gateway every environment's names reach.
pub(crate) fn gateway_certificate_environments(services: &Services) -> Vec<String> {
    let mut environments: Vec<String> = gateway_hosts(services, "ant-gateway")
        .into_iter()
        .map(|(_, env)| env)
        .collect();
    environments.sort();
    environments.dedup();
    environments
}

/// Renew this many days before the certificate expires.
const RENEW_WITHIN_DAYS: i64 = 60;

/// Let's Encrypt allows 5 identical certificates a week. One attempt a day, failed ones included,
/// keeps a failing renewal from turning into a retry storm.
fn attempt_interval() -> chrono::Duration {
    chrono::Duration::hours(24)
}

/// One issuance at a time.
static ISSUING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The TXT name a domain's DNS challenge is answered at. A wildcard's is its base domain's.
fn acme_domain(owned_domain: &str) -> String {
    let base = owned_domain.strip_prefix("*.").unwrap_or(owned_domain);
    format!("_acme-challenge.{base}")
}

/// Ok when an attempt may start, otherwise when the next one may.
pub(crate) fn attempt_allowed(
    last_attempt: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Result<(), DateTime<Utc>> {
    match last_attempt {
        Some(last) if now - last < attempt_interval() => Err(last + attempt_interval()),
        _ => Ok(()),
    }
}

fn last_attempt_path(certs_dir: &Path) -> PathBuf {
    certs_dir.join("last-attempt")
}

pub(crate) fn read_last_attempt(certs_dir: &Path) -> Result<Option<DateTime<Utc>>, anyhow::Error> {
    match std::fs::read_to_string(last_attempt_path(certs_dir)) {
        Ok(at) => Ok(Some(
            DateTime::parse_from_rfc3339(at.trim())?.with_timezone(&Utc),
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(crate) fn record_attempt(certs_dir: &Path, at: DateTime<Utc>) -> Result<(), anyhow::Error> {
    std::fs::create_dir_all(certs_dir)?;
    std::fs::write(last_attempt_path(certs_dir), at.to_rfc3339())?;
    Ok(())
}

/// Whether to renew a certificate with `days_left`, none meaning there's no certificate.
pub(crate) fn renewal_due(days_left: Option<i64>) -> bool {
    days_left.is_none_or(|days| days < RENEW_WITHIN_DAYS)
}

/// Days until the PEM certificate at `path` expires, none when there's no file.
pub(crate) fn certificate_days_left(path: &Path) -> Result<Option<i64>, anyhow::Error> {
    let pem = match std::fs::read(path) {
        Ok(pem) => pem,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let certificate = openssl::x509::X509::from_pem(&pem)?;
    let diff = openssl::asn1::Asn1Time::days_from_now(0)?.diff(certificate.not_after())?;
    Ok(Some(diff.days as i64))
}

/// Renew the gateway's certificate when it's within 60 days of expiring, through POST /cert/cert,
/// which allows one attempt a day. Run hourly from main.
pub async fn renew_gateway_certificate_if_due(
    root_dir: &Path,
    services: &Services,
    zookeeper_port: u16,
) {
    let environments = gateway_certificate_environments(services);
    let Some(environment) = environments.first() else {
        warn!("ANT-ERR-198: No ant-gateway in services.json to renew the certificate of");
        return;
    };
    let cert = secret_file_path(&root_dir.to_path_buf(), environment, "tls_cert");
    let days_left = match certificate_days_left(&cert) {
        Ok(days_left) => days_left,
        Err(e) => {
            warn!("ANT-ERR-160: Can't read {}: {e:#}", cert.display());
            return;
        }
    };
    if !renewal_due(days_left) {
        return;
    }

    info!("Gateway certificate has {days_left:?} days left, renewing");
    let req = ProvisionCertificateRequest {
        domains: GATEWAY_CERTIFICATE_DOMAINS
            .iter()
            .map(|d| d.to_string())
            .collect(),
        environments,
    };
    match reqwest::Client::new()
        .post(format!("http://localhost:{zookeeper_port}/cert/cert"))
        .json(&req)
        .send()
        .await
    {
        Ok(res) if res.status().is_success() => {
            info!("Renewed the gateway certificate, deploy ant-gateway to install it")
        }
        Ok(res) => info!(
            "Gateway certificate not renewed: {} {}",
            res.status(),
            res.text().await.unwrap_or_default()
        ),
        Err(e) => warn!("ANT-ERR-161: Failed to request the gateway certificate: {e:#}"),
    }
}

async fn clean_acme_records(
    state: &AntZookeeperState,
    domains: &Vec<String>,
) -> Result<bool, AntZookeeperError> {
    // Clean old ACME records because LetsEncrypt won't validate if there is more than 1 record there...
    let mut cleaned = false;
    for domain in domains {
        let records = state
            .dns
            .lock()
            .await
            .list_txt_records(&acme_domain(domain))
            .await?;

        for record in records {
            info!("Cleaning old ACME related record: {domain} => {record:?}");
            state.dns.lock().await.delete_txt_record(&record.id).await?;
            cleaned = true;
        }
    }

    Ok(cleaned)
}

#[derive(Serialize, Deserialize)]
pub struct ProvisionCertificateRequest {
    /// The environments whose gateway gets the certificate, as its tls_cert and tls_key secrets.
    pub environments: Vec<String>,
    pub domains: Vec<String>,
}

/// Write a certificate and its key as the gateway's tls_cert and tls_key secrets of each of
/// `environments`, replacing the previous ones. A deploy of ant-gateway pushes them to its host.
pub(crate) fn store_certificate(
    root_dir: &PathBuf,
    environments: &[String],
    certificate: &str,
    key: &str,
) -> Result<(), anyhow::Error> {
    for env in environments {
        if env.is_empty() || !env.chars().all(|c| c.is_ascii_lowercase()) {
            anyhow::bail!("invalid environment [{env}]");
        }
        for (name, content) in [("tls_cert", certificate), ("tls_key", key)] {
            let path = secret_file_path(root_dir, env, name);
            let dir = path.parent().expect("secret files are in a directory");
            std::fs::create_dir_all(dir)?;
            let tmp = dir.join(format!(".{name}.secret.tmp"));
            {
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(&tmp)?;
                file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
                file.write_all(content.as_bytes())?;
                file.sync_all()?;
            }
            std::fs::rename(&tmp, &path)?;
            info!("Wrote {}", path.display());
        }
    }
    Ok(())
}

async fn provision_certificate(
    State(state): State<AntZookeeperState>,
    Json(req): Json<ProvisionCertificateRequest>,
) -> Result<impl IntoResponse, AntZookeeperError> {
    if req.domains.is_empty() || req.environments.is_empty() {
        return Ok((
            StatusCode::BAD_REQUEST,
            "No domains or environments requested.".to_string(),
        ));
    }

    let Ok(_issuing) = ISSUING.try_lock() else {
        return Ok((
            StatusCode::CONFLICT,
            "A certificate is already being issued.".to_string(),
        ));
    };
    let certs_dir = state.root_dir.join("certs-db");
    let now = Utc::now();
    if let Err(next) = attempt_allowed(read_last_attempt(&certs_dir)?, now) {
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            format!(
                "One attempt a day, the next may start at {}.",
                next.to_rfc3339()
            ),
        ));
    }
    // Recorded before issuing, so a failed attempt counts too.
    record_attempt(&certs_dir, now)?;

    let persist_dir = state.root_dir.join("certs-db");
    create_dir_all(&persist_dir).await?;
    let persist = FilePersist::new(persist_dir);

    let dir = Directory::from_url(persist, state.acme_url.clone())?;

    let acc = dir.account(&state.acme_contact_email)?;

    // Clean old ACME records because LetsEncrypt won't validate if there is more than 1 record there...
    let cleaned = clean_acme_records(&state, &req.domains).await?;
    if cleaned {
        info!("Sleeping for some time before continuing to let DNS records propagate...");
        sleep(Duration::from_secs(10)).await;
        info!("Continuing!");
    }

    info!("Creating new order...");
    let mut order = acc.new_order(
        &req.domains[0],
        &req.domains[1..]
            .iter()
            .map(String::as_str)
            .collect::<Vec<&str>>(),
    )?;

    if order.is_validated() {
        info!("Order confirmed to be valid based on certificate store, returning early...");
        return Ok((StatusCode::OK, "Certificate provisioned.".to_string()));
    }

    let csr = loop {
        if let Some(csr) = order.confirm_validations() {
            info!("Challenge met, moving to providing private key material...");
            break csr;
        }

        let auths = order.authorizations()?;

        for auth in auths {
            let challenge = auth.dns_challenge();

            info!("Putting DNS record...");
            state
                .dns
                .lock()
                .await
                .put_txt_record(&acme_domain(auth.domain_name()), challenge.dns_proof())
                .await?;

            loop {
                info!("Polling dns for presence of record...");
                if state
                    .dns
                    .lock()
                    .await
                    .list_txt_records(&acme_domain(auth.domain_name()))
                    .await?
                    .iter()
                    .find(|record| record.content == challenge.dns_proof())
                    .is_some()
                {
                    break;
                }

                sleep(Duration::from_millis(500)).await;
            }

            info!("DNS records input, sleeping for propagation...");
            sleep(Duration::from_millis(30_000)).await;

            info!("Asking ACME to check...");
            challenge.validate(5_000)?;
            order.refresh()?;
        }
    };

    debug!("Generating private key...");
    let mut rng = state.rng;
    let priv_key = RsaPrivateKey::new(&mut rng, 2048)?;

    debug!("Generating PEM document...");
    let pem = priv_key.to_pkcs1_pem(base64ct::LineEnding::LF)?;

    debug!("Finalizing order...");
    let order_certificate = csr.finalize(&pem, 5_000)?;

    debug!("Downloading certificate...");
    let files = order_certificate.download_and_save_cert()?;

    debug!("Deleting TXT records created during the challenge...");
    clean_acme_records(&state, &req.domains).await?;

    store_certificate(
        &state.root_dir,
        &req.environments,
        files.certificate(),
        files.private_key(),
    )?;
    info!(
        "Certificate valid for {} more days, deploy ant-gateway to install it",
        files.valid_days_left()
    );

    Ok((StatusCode::OK, "Certificate provisioned.".to_string()))
}

pub fn routes() -> Routes<AntZookeeperState> {
    Routes::new().post("/cert", post(provision_certificate))
}

#[cfg(test)]
mod test {
    use std::os::unix::fs::PermissionsExt;

    use tempfile::TempDir;

    use chrono::{Duration, TimeZone, Utc};

    use super::{
        acme_domain, attempt_allowed, certificate_days_left, gateway_certificate_environments,
        read_last_attempt, record_attempt, renewal_due, store_certificate,
    };

    /// A wildcard's challenge lives at its base domain's name.
    #[test]
    fn acme_domain_of_a_wildcard_is_its_base_domains() {
        assert_eq!(
            acme_domain("*.beta.typesofants.org"),
            "_acme-challenge.beta.typesofants.org"
        );
        assert_eq!(
            acme_domain("typesofants.org"),
            "_acme-challenge.typesofants.org"
        );
    }

    #[test]
    fn attempt_allowed_once_a_day() {
        let now = Utc.with_ymd_and_hms(2026, 11, 28, 12, 0, 0).unwrap();

        assert!(attempt_allowed(None, now).is_ok());
        assert!(attempt_allowed(Some(now - Duration::hours(25)), now).is_ok());
        assert_eq!(
            attempt_allowed(Some(now - Duration::hours(1)), now),
            Err(now + Duration::hours(23))
        );
    }

    #[test]
    fn record_attempt_is_read_back() {
        let root = TempDir::new().unwrap();
        let at = Utc.with_ymd_and_hms(2026, 11, 28, 12, 0, 0).unwrap();
        assert_eq!(read_last_attempt(root.path()).unwrap(), None);

        record_attempt(root.path(), at).unwrap();

        assert_eq!(read_last_attempt(root.path()).unwrap(), Some(at));
    }

    /// Only the gateway serves the certificate, and there's one for every environment: beta's
    /// names are served by prod's gateway, so beta gets no copy.
    #[test]
    fn gateway_certificate_environments_are_where_ant_gateway_runs() {
        let services: ant_library::services::Services = serde_json::from_value(serde_json::json!({
            "hosts": {
                "antworker001": {
                    "architecture": "arm",
                    "auto_deployable": true,
                    "services": [
                        { "env": "prod", "project": "ant-gateway" },
                        { "env": "prod", "project": "ant-on-the-web" }
                    ]
                },
                "antworker002": {
                    "architecture": "arm",
                    "auto_deployable": true,
                    "services": [{ "env": "beta", "project": "ant-on-the-web" }]
                }
            }
        }))
        .unwrap();

        assert_eq!(gateway_certificate_environments(&services), vec!["prod"]);
    }

    /// Renew 60 days ahead, or when there's no certificate at all.
    #[test]
    fn renewal_due_within_60_days_of_expiry() {
        assert!(renewal_due(None));
        assert!(renewal_due(Some(59)));
        assert!(!renewal_due(Some(60)));
    }

    #[test]
    fn certificate_days_left_reads_the_expiry() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("tls_cert.secret");
        let key =
            openssl::pkey::PKey::from_rsa(openssl::rsa::Rsa::generate(2048).unwrap()).unwrap();
        let mut builder = openssl::x509::X509::builder().unwrap();
        builder.set_pubkey(&key).unwrap();
        builder
            .set_not_before(&openssl::asn1::Asn1Time::days_from_now(0).unwrap())
            .unwrap();
        builder
            .set_not_after(&openssl::asn1::Asn1Time::days_from_now(30).unwrap())
            .unwrap();
        builder
            .sign(&key, openssl::hash::MessageDigest::sha256())
            .unwrap();
        std::fs::write(&path, builder.build().to_pem().unwrap()).unwrap();

        let days = certificate_days_left(&path).unwrap().unwrap();

        assert!((29..=30).contains(&days), "{days}");
        assert_eq!(
            certificate_days_left(&root.path().join("missing")).unwrap(),
            None
        );
    }

    fn read(root: &TempDir, env: &str, name: &str) -> String {
        std::fs::read_to_string(
            root.path()
                .join("secrets-db")
                .join(env)
                .join(format!("{name}.secret")),
        )
        .unwrap()
    }

    /// One certificate serves every environment it's requested for, as the gateway's secrets.
    #[test]
    fn store_certificate_writes_the_gateway_secrets_of_each_environment() {
        let root = TempDir::new().unwrap();

        store_certificate(
            &root.path().to_path_buf(),
            &["prod".to_string(), "beta".to_string()],
            "CERT",
            "KEY",
        )
        .unwrap();

        for env in ["prod", "beta"] {
            assert_eq!(read(&root, env, "tls_cert"), "CERT");
            assert_eq!(read(&root, env, "tls_key"), "KEY");
        }
    }

    #[test]
    fn store_certificate_replaces_the_previous_one_readable_only_by_its_owner() {
        let root = TempDir::new().unwrap();
        let envs = ["prod".to_string()];
        store_certificate(&root.path().to_path_buf(), &envs, "OLD", "OLD").unwrap();

        store_certificate(&root.path().to_path_buf(), &envs, "CERT", "KEY").unwrap();

        assert_eq!(read(&root, "prod", "tls_key"), "KEY");
        let key = root
            .path()
            .join("secrets-db")
            .join("prod")
            .join("tls_key.secret");
        assert_eq!(
            std::fs::metadata(key).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn store_certificate_refuses_an_environment_that_isnt_a_name() {
        let root = TempDir::new().unwrap();

        assert!(
            store_certificate(&root.path().to_path_buf(), &["../x".to_string()], "C", "K").is_err()
        );
    }
}
