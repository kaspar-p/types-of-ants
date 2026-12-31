use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use ant_library::secret::format::PemCertificate;
use chrono::{DateTime, Utc};

use ant_library::rng::{RandAdapter, Rng};
use ant_library::routes::Routes;
use axum::{extract::State, response::IntoResponse, routing::post, Json};
use http::StatusCode;
use instant_acme::{
    Account, AuthorizationStatus, ChallengeType, Identifier, NewAccount, NewOrder, OrderStatus,
    RetryPolicy,
};
use openssl::{
    hash::MessageDigest,
    pkey::PKey,
    stack::Stack,
    x509::{extension::SubjectAlternativeName, X509ReqBuilder},
};
use rsa::{pkcs1::EncodeRsaPrivateKey, PrivateKey};
use serde::{Deserialize, Serialize};
use tokio::time::sleep;
use tracing::{debug, info, warn};

use ant_library::services::Services;

use crate::{
    certs::{certs_dir, CertStore},
    err::AntZookeeperError,
    event_loop::routes::gateway_hosts,
    secrets::{SecretId, SecretStore},
    state::AntZookeeperState,
};

/// The gateway's certificate and key, as secrets.
const CERTIFICATE_SECRET: &str = "tls_cert";
const KEY_SECRET: &str = "tls_key";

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

/// The certificate's private key, PKCS#1 PEM, which ACME's CSR is signed with.
fn private_key_pem(rng: &dyn Rng) -> Result<String, anyhow::Error> {
    let key = PrivateKey::new(&mut RandAdapter(rng), 2048)?;
    Ok(key.to_pkcs1_pem(base64ct::LineEnding::LF)?.to_string())
}

/// The CSR, DER, that finalizes an order: every domain as a DNS name, signed with `key_pem`, the
/// certificate's private key.
fn certificate_request(key_pem: &str, domains: &[String]) -> Result<Vec<u8>, anyhow::Error> {
    let key = PKey::private_key_from_pem(key_pem.as_bytes())?;
    let mut builder = X509ReqBuilder::new()?;
    builder.set_pubkey(&key)?;
    let mut names = SubjectAlternativeName::new();
    for domain in domains {
        names.dns(domain);
    }
    let mut extensions = Stack::new()?;
    extensions.push(names.build(&builder.x509v3_context(None))?)?;
    builder.add_extensions(&extensions)?;
    builder.sign(&key, MessageDigest::sha256())?;
    Ok(builder.build().to_der()?)
}

/// ant-zookeeper's ACME account, from certs-db, or registered with the contact email and kept
/// there when there's none yet.
async fn acme_account(state: &AntZookeeperState) -> Result<Account, anyhow::Error> {
    let store = CertStore::new(&state.root_dir, state.secrets.clone());
    if let Some(credentials) = store.account()? {
        return Ok(Account::builder()?.from_credentials(credentials).await?);
    }

    info!("No ACME account in certs-db, registering one...");
    let contact = format!("mailto:{}", state.acme_contact_email);
    let (account, credentials) = Account::builder()?
        .create(
            &NewAccount {
                contact: &[&contact],
                terms_of_service_agreed: true,
                only_return_existing: false,
            },
            state.acme_url.clone(),
            None,
        )
        .await?;
    store.save_account(&credentials)?;
    Ok(account)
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

/// Days until `environment`'s gateway certificate expires, none when it has none.
pub(crate) fn certificate_days_left(
    secrets: &SecretStore,
    environment: &str,
) -> Result<Option<i64>, anyhow::Error> {
    let id = SecretId::new(environment, CERTIFICATE_SECRET, None);
    if !secrets.exists(id)? {
        return Ok(None);
    }
    let pem = secrets.load(id)?.parse::<PemCertificate>()?;
    let certificate = openssl::x509::X509::from_pem(pem.0.as_bytes())?;
    let diff = openssl::asn1::Asn1Time::days_from_now(0)?.diff(certificate.not_after())?;
    Ok(Some(diff.days as i64))
}

/// Renew the gateway's certificate when it's within 60 days of expiring, through POST /cert/cert,
/// which allows one attempt a day. Run hourly from main.
pub async fn renew_gateway_certificate_if_due(
    secrets: &SecretStore,
    services: &Services,
    zookeeper_port: u16,
) {
    let environments = gateway_certificate_environments(services);
    let Some(environment) = environments.first() else {
        warn!("ANT-ERR-198: No ant-gateway in services.json to renew the certificate of");
        return;
    };
    let days_left = {
        let (secrets, environment) = (secrets.clone(), environment.clone());
        tokio::task::spawn_blocking(move || certificate_days_left(&secrets, &environment)).await
    };
    let days_left = match days_left {
        Ok(Ok(days_left)) => days_left,
        Ok(Err(e)) => {
            warn!("ANT-ERR-160: Can't read {environment}'s {CERTIFICATE_SECRET}: {e:#}");
            return;
        }
        Err(e) => {
            warn!(
                "ANT-ERR-160: Can't read {environment}'s {CERTIFICATE_SECRET}: {}",
                ant_library::errors::chain(&e)
            );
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
        Err(e) => warn!(
            "ANT-ERR-161: Failed to request the gateway certificate: {}",
            ant_library::errors::chain(&e)
        ),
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
    secrets: &SecretStore,
    environments: &[String],
    certificate: &str,
    key: &str,
) -> Result<(), anyhow::Error> {
    for env in environments {
        if env.is_empty() || !env.chars().all(|c| c.is_ascii_lowercase()) {
            anyhow::bail!("invalid environment [{env}]");
        }
        for (name, content) in [(CERTIFICATE_SECRET, certificate), (KEY_SECRET, key)] {
            let path = secrets.write(SecretId::new(env, name, None), content.as_bytes())?;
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
    let certs_dir = certs_dir(&state.root_dir);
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

    let account = acme_account(&state).await?;

    // Clean old ACME records because LetsEncrypt won't validate if there is more than 1 record there...
    let cleaned = clean_acme_records(&state, &req.domains).await?;
    if cleaned {
        info!("Sleeping for some time before continuing to let DNS records propagate...");
        sleep(Duration::from_secs(10)).await;
        info!("Continuing!");
    }

    info!("Creating new order...");
    let identifiers: Vec<Identifier> = req
        .domains
        .iter()
        .map(|domain| Identifier::Dns(domain.clone()))
        .collect();
    let mut order = account.new_order(&NewOrder::new(&identifiers)).await?;

    let mut authorizations = order.authorizations();
    while let Some(authorization) = authorizations.next().await {
        let mut authorization = authorization?;
        match authorization.status {
            // Let's Encrypt keeps a validated domain's authorization for a while.
            AuthorizationStatus::Valid => continue,
            AuthorizationStatus::Pending => {}
            status => {
                return Err(anyhow::anyhow!("ACME authorization is {status:?}").into());
            }
        }

        let mut challenge = authorization
            .challenge(ChallengeType::Dns01)
            .ok_or_else(|| anyhow::anyhow!("ACME offered no DNS challenge"))?;
        let name = acme_domain(&challenge.identifier().to_string());
        let proof = challenge.key_authorization().dns_value();

        info!("Putting DNS record...");
        state
            .dns
            .lock()
            .await
            .put_txt_record(&name, proof.clone())
            .await?;

        loop {
            info!("Polling dns for presence of record...");
            if state
                .dns
                .lock()
                .await
                .list_txt_records(&name)
                .await?
                .iter()
                .any(|record| record.content == proof)
            {
                break;
            }

            sleep(Duration::from_millis(500)).await;
        }

        info!("DNS records input, sleeping for propagation...");
        sleep(Duration::from_millis(30_000)).await;

        info!("Asking ACME to check...");
        challenge.set_ready().await?;
    }

    let status = order
        .poll_ready(&RetryPolicy::new().timeout(Duration::from_secs(120)))
        .await?;
    if status != OrderStatus::Ready {
        return Err(anyhow::anyhow!("ACME order is {status:?}, not ready").into());
    }
    info!("Challenge met, moving to providing private key material...");

    debug!("Generating private key...");
    let key = private_key_pem(&*state.rng)?;

    debug!("Finalizing order...");
    order
        .finalize_csr(&certificate_request(&key, &req.domains)?)
        .await?;

    debug!("Downloading certificate...");
    let certificate = order.poll_certificate(&RetryPolicy::new()).await?;

    debug!("Deleting TXT records created during the challenge...");
    clean_acme_records(&state, &req.domains).await?;

    store_certificate(&state.secrets, &req.environments, &certificate, &key)?;
    info!("Certificate issued, deploy ant-gateway to install it");

    Ok((StatusCode::OK, "Certificate provisioned.".to_string()))
}

pub fn routes() -> Routes<AntZookeeperState> {
    Routes::new().post("/cert", post(provision_certificate))
}

#[cfg(test)]
mod test {
    use tempfile::TempDir;

    use crate::secrets::{memory::store_with_identity, SecretId, SecretStore};

    use chrono::{Duration, TimeZone, Utc};

    use super::{
        acme_domain, attempt_allowed, certificate_days_left, certificate_request,
        gateway_certificate_environments, private_key_pem, read_last_attempt, record_attempt,
        renewal_due, store_certificate,
    };

    /// The certificate's key is what ACME's CSR is signed with, so openssl has to read it back
    /// as a whole, valid 2048-bit RSA key.
    #[test]
    fn private_key_pem_is_a_valid_2048_bit_rsa_key() {
        let pem = private_key_pem(&ant_library::rng::TestSeededRng::new(1)).unwrap();

        let key = openssl::rsa::Rsa::private_key_from_pem(pem.as_bytes()).unwrap();
        assert_eq!(key.size() * 8, 2048);
        assert!(key.check_key().unwrap());
    }

    /// The CSR asks for every domain, and is signed with the certificate's key.
    #[test]
    fn certificate_request_names_every_domain() {
        let pem = private_key_pem(&ant_library::rng::TestSeededRng::new(1)).unwrap();
        let domains = super::GATEWAY_CERTIFICATE_DOMAINS.map(String::from);

        let der = certificate_request(&pem, &domains).unwrap();

        let csr = openssl::x509::X509Req::from_der(&der).unwrap();
        let key = openssl::pkey::PKey::private_key_from_pem(pem.as_bytes()).unwrap();
        assert!(csr.verify(&key).unwrap());
        let text = String::from_utf8(csr.to_text().unwrap()).unwrap();
        for domain in domains {
            assert!(text.contains(&format!("DNS:{domain}")), "{domain}: {text}");
        }
    }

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
        let secrets = store_with_identity(root.path());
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
        secrets
            .write(
                SecretId::new("prod", "tls_cert", None),
                &builder.build().to_pem().unwrap(),
            )
            .unwrap();

        let days = certificate_days_left(&secrets, "prod").unwrap().unwrap();

        assert!((29..=30).contains(&days), "{days}");
        assert_eq!(certificate_days_left(&secrets, "beta").unwrap(), None);
    }

    fn read(secrets: &SecretStore, env: &str, name: &str) -> String {
        String::from_utf8(secrets.read(SecretId::new(env, name, None)).unwrap()).unwrap()
    }

    /// One certificate serves every environment it's requested for, as the gateway's secrets.
    #[test]
    fn store_certificate_writes_the_gateway_secrets_of_each_environment() {
        let root = TempDir::new().unwrap();
        let secrets = store_with_identity(root.path());

        store_certificate(
            &secrets,
            &["prod".to_string(), "beta".to_string()],
            "CERT",
            "KEY",
        )
        .unwrap();

        for env in ["prod", "beta"] {
            assert_eq!(read(&secrets, env, "tls_cert"), "CERT");
            assert_eq!(read(&secrets, env, "tls_key"), "KEY");
            assert!(secrets
                .encrypted_path(SecretId::new(env, "tls_key", None))
                .unwrap()
                .exists());
        }
    }

    #[test]
    fn store_certificate_replaces_the_previous_one() {
        let root = TempDir::new().unwrap();
        let secrets = store_with_identity(root.path());
        let envs = ["prod".to_string()];
        store_certificate(&secrets, &envs, "OLD", "OLD").unwrap();

        store_certificate(&secrets, &envs, "CERT", "KEY").unwrap();

        assert_eq!(read(&secrets, "prod", "tls_key"), "KEY");
    }

    #[test]
    fn store_certificate_refuses_an_environment_that_isnt_a_name() {
        let root = TempDir::new().unwrap();
        let secrets = store_with_identity(root.path());

        assert!(store_certificate(&secrets, &["../x".to_string()], "C", "K").is_err());
    }
}
