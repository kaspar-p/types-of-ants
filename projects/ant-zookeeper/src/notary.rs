//! ant-notary, the fleet's CA (spire-server), as the laptop reaches it: `ah tool notary` and
//! ant-zookeeper run its CLI, in `ah dev ant-notary`'s container or over SSH on its host, and mint
//! the laptop's certificates with it, which SPIRE has no macOS agent to.
//! docs/design/2026-12-13-mtls.md, The laptop.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use ant_library::{identity, services::Services, tls::Files};
use anyhow::Context;
use base64ct::{Base64, Encoding};
use openssl::{asn1::Asn1Time, pkey::PKey, x509::X509};
use serde::Deserialize;

/// How long a laptop certificate lives, as long as any SVID: ant-notary's default_x509_svid_ttl.
const MINTED_TTL: &str = "1128h";

/// A laptop certificate older than this is minted again, so one that's in use always has 45 days
/// left, and a week away from ant-notary costs nothing.
pub const RENEW_AFTER: Duration = Duration::from_secs(2 * 24 * 60 * 60);

/// spire-server's CLI: in `ah dev ant-notary`'s container, or on ant-notary's host over SSH.
pub enum Server {
    Dev { agent_persist: PathBuf },
    Prod { host: String, service_id: String },
}

/// Runs spire-server, as ant-host-agent installs it, with the script's arguments, as the ant user:
/// ant-notary's run.sh gives its admin socket ant's group.
const SPIRE_SERVER_SH: &str = r#"set -euo pipefail
service_id="$1"; shift
exec "/home/ant/service/$service_id/current/spire-server" "$@" -socketPath /home/ant/persist/ant-notary/admin/api.sock"#;

/// Writes a join token where ant-notary-agent's run.sh reads it, in the join/ directory its run.sh
/// gives ant's group, readable only by ant and the agent, root.
const WRITE_JOIN_TOKEN_SH: &str = r#"set -euo pipefail
join=/home/ant/persist/ant-notary-agent/join
[[ -d "$join" ]] || { echo "$join doesn't exist: deploy ant-notary-agent to this host first" >&2; exit 1; }
umask 077
printf '%s' "$1" > "$join/join_token"
echo "$join/join_token""#;

impl Server {
    pub async fn run<S: AsRef<str>>(&self, args: &[S]) -> Result<String, anyhow::Error> {
        let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
        match self {
            Server::Dev { .. } => {
                let output = tokio::process::Command::new("docker")
                    .args(["exec", "ant-notary-dev", "/service/spire-server"])
                    .args(&args)
                    .args(["-socketPath", "/persist/admin/api.sock"])
                    .output()
                    .await
                    .context("running docker exec")?;
                anyhow::ensure!(
                    output.status.success(),
                    "spire-server {}: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&output.stderr).trim()
                );
                Ok(String::from_utf8_lossy(&output.stdout).into_owned())
            }
            Server::Prod { host, service_id } => {
                let mut script_args = vec![service_id.as_str()];
                script_args.extend(&args);
                crate::remote::run_as_ant(host, SPIRE_SERVER_SH, &script_args)
                    .await
                    .map_err(|e| anyhow::anyhow!("spire-server {} on {host}: {e}", args.join(" ")))
            }
        }
    }

    /// Writes `token` where `host`'s ant-notary-agent reads it, and says where.
    pub async fn write_join_token(&self, host: &str, token: &str) -> Result<String, anyhow::Error> {
        match self {
            Server::Dev { agent_persist } => {
                let join = agent_persist.join("join");
                let path = join.join("join_token");
                std::fs::create_dir_all(&join)?;
                crate::secrets::write_private(&path, token.as_bytes())?;
                Ok(path.display().to_string())
            }
            Server::Prod { .. } => {
                let at = crate::remote::run_as_ant(host, WRITE_JOIN_TOKEN_SH, &[token])
                    .await
                    .map_err(|e| anyhow::anyhow!("writing the join token on {host}: {e}"))?;
                Ok(format!("{host}:{}", at.trim()))
            }
        }
    }
}

impl Server {
    /// dev's, `ah dev ant-notary`'s container, or prod's, ant-notary's host in services.json, the
    /// one CA for every environment.
    pub fn new(env: &str, root: &Path) -> Result<Self, anyhow::Error> {
        Ok(match env {
            "dev" => Server::Dev {
                agent_persist: root.join("projects/ant-notary-agent/dev-fs/persist"),
            },
            _ => {
                let services = Services::from_path(&root.join("services.json"))
                    .context("reading services.json")?;
                let (host, service) = services
                    .list_hosts_with_project("ant-notary")
                    .into_iter()
                    .next()
                    .context("ant-notary is on no host in services.json")?;
                Server::Prod {
                    host: host.to_string(),
                    service_id: service.id().to_string(),
                }
            }
        })
    }

    /// A certificate for the dotted `name`, valid MINTED_TTL, with its key and the roots.
    pub async fn mint(&self, name: &str) -> Result<Minted, anyhow::Error> {
        let output = self
            .run(&[
                "x509",
                "mint",
                "-spiffeID",
                &identity::spiffe_id(name),
                "-dns",
                name,
                "-ttl",
                MINTED_TTL,
                "-output",
                "json",
            ])
            .await?;
        Minted::from_json(&output)
    }
}

/// `spire-server x509 mint -output json`'s answer: base64 DER, the certificate then its chain, a
/// PKCS #8 key, and the roots.
#[derive(Deserialize)]
pub struct Minted {
    x509_svid: Vec<String>,
    private_key: String,
    root_cas: Vec<String>,
}

impl Minted {
    pub fn from_json(output: &str) -> Result<Self, anyhow::Error> {
        let minted: Minted =
            serde_json::from_str(output).context("reading spire-server's certificate")?;
        anyhow::ensure!(
            !minted.x509_svid.is_empty(),
            "spire-server minted no certificate"
        );
        anyhow::ensure!(!minted.root_cas.is_empty(), "spire-server sent no roots");
        Ok(minted)
    }

    /// Writes the identity's files as PEM, like spiffe-helper writes a service's, the key
    /// readable only by its owner. The key goes last: a reader sees the files written once all
    /// three are.
    pub fn write(&self, files: &Files) -> Result<(), anyhow::Error> {
        std::fs::create_dir_all(files.dir())
            .with_context(|| format!("making {}", files.dir().display()))?;
        let dir = files.dir();
        crate::secrets::write_private(
            &dir.join(identity::CERTIFICATE_FILE),
            &certificates(&self.x509_svid)?,
        )?;
        crate::secrets::write_private(
            &dir.join(identity::ROOTS_FILE),
            &certificates(&self.root_cas)?,
        )?;
        let key = PKey::private_key_from_pkcs8(&der(&self.private_key)?)
            .context("reading the minted key")?;
        crate::secrets::write_private(
            &dir.join(identity::KEY_FILE),
            &key.private_key_to_pem_pkcs8()?,
        )
    }
}

fn der(base64: &str) -> Result<Vec<u8>, anyhow::Error> {
    Base64::decode_vec(base64).map_err(|e| anyhow::anyhow!("base64: {e}"))
}

fn certificates(each: &[String]) -> Result<Vec<u8>, anyhow::Error> {
    let mut pem = Vec::new();
    for certificate in each {
        pem.extend(X509::from_der(&der(certificate)?)?.to_pem()?);
    }
    Ok(pem)
}

/// Mints the dotted `name`'s certificate into `files` when there's none or it's older than
/// RENEW_AFTER. Whether it minted one.
pub async fn keep(server: &Server, files: &Files, name: &str) -> Result<bool, anyhow::Error> {
    if files.written() && !due(files)? {
        return Ok(false);
    }
    server.mint(name).await?.write(files)?;
    Ok(true)
}

/// The certificate in `files` was issued over RENEW_AFTER ago.
fn due(files: &Files) -> Result<bool, anyhow::Error> {
    let path = files.dir().join(identity::CERTIFICATE_FILE);
    let pem = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let certificate = X509::from_pem(&pem)?;
    let age = certificate
        .not_before()
        .diff(&*Asn1Time::days_from_now(0)?)?;
    let age = Duration::from_secs(age.days.max(0) as u64 * 86400 + age.secs.max(0) as u64);
    Ok(age > RENEW_AFTER)
}

/// Where the laptop keeps the dotted `name`'s identity: secrets/dev/tls/<name>/, gitignored.
pub fn laptop_files(root: &Path, name: &str) -> Files {
    Files::new(root.join("secrets/dev/tls").join(name))
}

/// The person at the laptop's identity, user.<$USER>, which `ah curl` reaches services as.
pub fn user_name() -> Result<String, anyhow::Error> {
    Ok(identity::user_name(&std::env::var("USER").context("USER")?))
}

/// The person at the laptop's identity's files in the repository at `root`, minted first when
/// there are none or they're due: what `ah curl` and `ah tool db query` reach services as. The
/// login keychain holds the same certificate, for browsers on ant-gateway's internal routes.
pub async fn person_files(root: &Path) -> Result<Files, anyhow::Error> {
    let user = user_name()?;
    let files = laptop_files(root, &user);
    if keep(&Server::new("prod", root)?, &files, &user).await? {
        tracing::info!("Minted {user} into {}", files.dir().display());
    }
    if cfg!(target_os = "macos") {
        // A browser without it is refused by internal routes, the caller here isn't.
        match crate::keychain::login_keychain()
            .and_then(|keychain| crate::keychain::keep(&files, &user, &keychain))
        {
            Ok(true) => tracing::info!("Put {user} in the login keychain, for browsers"),
            Ok(false) => {}
            Err(e) => tracing::warn!("ANT-ERR-227: Can't put {user} in the login keychain: {e:#}"),
        }
    }
    Ok(files)
}

/// A host's agent, by the alias its join token gave it: every entry on the host hangs under it, so
/// it's issued only there.
pub fn node_id(host: &str) -> String {
    format!("spiffe://{}/node/{host}", identity::TRUST_DOMAIN)
}

/// spire-server's arguments for the entry issuing the dotted `name` on `host`, only to
/// `service_id`'s identity unit there.
pub fn entry_args(host: &str, name: &str, service_id: &str) -> Vec<String> {
    vec![
        "entry".to_string(),
        "create".to_string(),
        "-parentID".to_string(),
        node_id(host),
        "-spiffeID".to_string(),
        identity::spiffe_id(name),
        "-dns".to_string(),
        name.to_string(),
        "-selector".to_string(),
        format!("systemd:id:{}", identity::identity_unit(service_id)),
    ]
}

/// `entry show -output json`'s answer.
#[derive(Deserialize)]
pub struct Entries {
    #[serde(default)]
    pub entries: Vec<Entry>,
}

impl Entries {
    /// Whether one of them issues the SPIFFE ID `spiffe_id`.
    pub fn issue(&self, spiffe_id: &str) -> bool {
        self.entries.iter().any(|e| e.spiffe_id.uri() == spiffe_id)
    }

    /// The IDs of those issuing anything but `spiffe_id`.
    pub fn stale(&self, spiffe_id: &str) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|e| e.spiffe_id.uri() != spiffe_id)
            .map(|e| e.id.as_str())
            .collect()
    }
}

#[derive(Deserialize)]
pub struct Entry {
    pub id: String,
    /// What it's issued under: a host's node alias, or for an alias, the agent it stands for.
    pub parent_id: SpiffeId,
    pub spiffe_id: SpiffeId,
}

#[derive(Deserialize)]
pub struct SpiffeId {
    trust_domain: String,
    path: String,
}

impl SpiffeId {
    pub fn uri(&self) -> String {
        format!("spiffe://{}{}", self.trust_domain, self.path)
    }
}

impl Server {
    /// The entries on `host` issuing to `service_id`'s identity unit.
    pub async fn entries(&self, host: &str, service_id: &str) -> Result<Entries, anyhow::Error> {
        let selector = format!("systemd:id:{}", identity::identity_unit(service_id));
        self.show_entries(&["-parentID", &node_id(host), "-selector", &selector])
            .await
    }

    /// The entries issuing the SPIFFE ID `spiffe_id`, like a host's node alias, whose parents are
    /// the agents it stands for.
    pub async fn entries_issuing(&self, spiffe_id: &str) -> Result<Entries, anyhow::Error> {
        self.show_entries(&["-spiffeID", spiffe_id]).await
    }

    /// The entries `filter` selects.
    async fn show_entries(&self, filter: &[&str]) -> Result<Entries, anyhow::Error> {
        let args = [&["entry", "show"], filter, &["-output", "json"]].concat();
        serde_json::from_str(&self.run(&args).await?).context("reading spire-server's entries")
    }
}

/// Where a deployed service's identity comes from: ant-notary's entries.
#[async_trait::async_trait]
pub trait Registrar: Send + Sync {
    /// Writes the entry issuing the dotted `name` on `host` to `service_id`'s identity unit,
    /// unless it's there already, and deletes the unit's entries there issuing any other name.
    /// Whether it wrote one.
    async fn ensure_entry(
        &self,
        host: &str,
        name: &str,
        service_id: &str,
    ) -> Result<bool, anyhow::Error>;
}

#[async_trait::async_trait]
impl Registrar for Server {
    async fn ensure_entry(
        &self,
        host: &str,
        name: &str,
        service_id: &str,
    ) -> Result<bool, anyhow::Error> {
        let entries = self.entries(host, service_id).await?;
        // A unit has one identity: one for another name is from before the project changed role.
        let wanted = identity::spiffe_id(name);
        for id in entries.stale(&wanted) {
            self.run(&["entry", "delete", "-entryID", id]).await?;
            tracing::info!(
                "Deleted {service_id}'s entry {id} on {host}, issuing another name than {name}"
            );
        }
        if entries.issue(&wanted) {
            return Ok(false);
        }
        self.run(&entry_args(host, name, service_id)).await?;
        Ok(true)
    }
}

#[cfg(test)]
mod test {
    use ant_library::tls::Files;
    use base64ct::{Base64, Encoding};
    use openssl::{
        asn1::Asn1Time,
        ec::{EcGroup, EcKey},
        hash::MessageDigest,
        nid::Nid,
        pkey::{PKey, Private},
        x509::{extension::SubjectAlternativeName, X509NameBuilder, X509},
    };
    use serde_json::json;
    use tempfile::TempDir;

    use super::{due, entry_args, Entries, Minted};

    fn key() -> PKey<Private> {
        let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
        PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap()
    }

    /// A certificate for the dotted `name`, signed by `signer`, issued `days_ago`.
    fn certificate(name: &str, key: &PKey<Private>, signer: &PKey<Private>, days_ago: u32) -> X509 {
        let mut subject = X509NameBuilder::new().unwrap();
        subject.append_entry_by_nid(Nid::COMMONNAME, name).unwrap();
        let subject = subject.build();
        let mut builder = X509::builder().unwrap();
        builder.set_version(2).unwrap();
        builder.set_subject_name(&subject).unwrap();
        builder.set_issuer_name(&subject).unwrap();
        builder.set_pubkey(key).unwrap();
        let now = chrono::Utc::now().timestamp();
        builder
            .set_not_before(&Asn1Time::from_unix(now - i64::from(days_ago) * 86400).unwrap())
            .unwrap();
        builder
            .set_not_after(&Asn1Time::days_from_now(47).unwrap())
            .unwrap();
        let san = SubjectAlternativeName::new()
            .dns(name)
            .build(&builder.x509v3_context(None, None))
            .unwrap();
        builder.append_extension(san).unwrap();
        builder.sign(signer, MessageDigest::sha256()).unwrap();
        builder.build()
    }

    /// spire-server's answer for `name`, issued `days_ago`.
    fn minted(name: &str, days_ago: u32) -> String {
        let root_key = key();
        let root = certificate("root", &root_key, &root_key, 0);
        let leaf_key = key();
        let leaf = certificate(name, &leaf_key, &root_key, days_ago);
        let der = |c: &X509| Base64::encode_string(&c.to_der().unwrap());
        json!({
            "x509_svid": [der(&leaf), der(&root)],
            "private_key": Base64::encode_string(&leaf_key.private_key_to_pkcs8().unwrap()),
            "root_cas": [der(&root)],
        })
        .to_string()
    }

    #[test]
    fn minted_files_are_the_identitys() {
        let dir = TempDir::new().unwrap();
        let files = Files::new(dir.path().join("service.ant-zookeeper.infra"));

        Minted::from_json(&minted("service.ant-zookeeper.infra", 0))
            .unwrap()
            .write(&files)
            .unwrap();

        assert!(files.written());
        assert_eq!(files.name().unwrap(), "service.ant-zookeeper.infra");
        // A client reads the certificate's chain, its key and the roots.
        assert!(ant_library::tls::client(&files, "localhost").is_ok());
    }

    #[test]
    fn minted_without_roots_is_refused() {
        let mut answer: serde_json::Value =
            serde_json::from_str(&minted("user.kaspar", 0)).unwrap();
        answer["root_cas"] = json!([]);

        assert!(Minted::from_json(&answer.to_string()).is_err());
    }

    #[test]
    fn due_after_two_days() {
        let dir = TempDir::new().unwrap();
        let fresh = Files::new(dir.path().join("fresh"));
        let old = Files::new(dir.path().join("old"));
        Minted::from_json(&minted("user.kaspar", 1))
            .unwrap()
            .write(&fresh)
            .unwrap();
        Minted::from_json(&minted("user.kaspar", 3))
            .unwrap()
            .write(&old)
            .unwrap();

        assert!(!due(&fresh).unwrap());
        assert!(due(&old).unwrap());
    }

    #[test]
    fn entries_read_spire_servers_json() {
        let json = r#"{"entries":[{"admin":false,"created_at":"1798339794","dns_names":["machine.antworker001"],"downstream":false,"expires_at":"0","federates_with":[],"hint":"","id":"b2868660-7a4a-4464-b9a7-0005e1046291","jwt_svid_ttl":0,"parent_id":{"path":"/node/antworker001","trust_domain":"typesofants.org"},"revision_number":"0","selectors":[{"type":"systemd","value":"id:ant-host-agent-identity.service"}],"spiffe_id":{"path":"/machine/antworker001","trust_domain":"typesofants.org"},"store_svid":false,"wit_svid_ttl":0,"x509_svid_ttl":0}],"next_page_token":""}"#;

        let entries: Entries = serde_json::from_str(json).unwrap();

        let entry = &entries.entries[0];
        assert_eq!(entry.id, "b2868660-7a4a-4464-b9a7-0005e1046291");
        assert_eq!(
            entry.spiffe_id.uri(),
            "spiffe://typesofants.org/machine/antworker001"
        );
        assert_eq!(
            entry.parent_id.uri(),
            "spiffe://typesofants.org/node/antworker001"
        );
    }

    /// A project moved to another role, like to `infra`, has its unit's entry for the old name
    /// still there: the unit would get both certificates, and spiffe-helper writes either.
    #[test]
    fn entries_naming_another_are_stale() {
        let entry = |id: &str, role: &str| {
            format!(
                r#"{{"id":"{id}","parent_id":{{"path":"/node/antworker001","trust_domain":"typesofants.org"}},"selectors":[{{"type":"systemd","value":"id:ant-gateway-identity.service"}}],"spiffe_id":{{"path":"/service/ant-gateway/{role}","trust_domain":"typesofants.org"}}}}"#
            )
        };
        let json = format!(
            r#"{{"entries":[{},{}],"next_page_token":""}}"#,
            entry("old", "prod"),
            entry("new", "infra")
        );
        let entries: Entries = serde_json::from_str(&json).unwrap();
        let infra = "spiffe://typesofants.org/service/ant-gateway/infra";

        assert!(entries.issue(infra));
        assert_eq!(entries.stale(infra), vec!["old"]);
        assert!(!entries.issue("spiffe://typesofants.org/service/ant-gateway/beta"));
    }

    #[test]
    fn entries_read_an_empty_answer() {
        let entries: Entries = serde_json::from_str(r#"{"next_page_token":""}"#).unwrap();

        assert!(entries.entries.is_empty());
    }

    #[test]
    fn entry_args_issue_the_name_on_the_host_to_its_identity_unit() {
        assert_eq!(
            entry_args(
                "antworker006",
                "service.ant-data-farm.prod",
                "ant-data-farm"
            ),
            vec![
                "entry",
                "create",
                "-parentID",
                "spiffe://typesofants.org/node/antworker006",
                "-spiffeID",
                "spiffe://typesofants.org/service/ant-data-farm/prod",
                "-dns",
                "service.ant-data-farm.prod",
                "-selector",
                "systemd:id:ant-data-farm-identity.service",
            ]
        );
    }
}
