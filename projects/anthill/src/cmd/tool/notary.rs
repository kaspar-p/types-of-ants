use std::path::PathBuf;

use ant_library::{identity, services::Services};
use ant_zookeeper::secrets::{SecretId, SecretStore};
use anyhow::Context;
use openssl::{
    asn1::Asn1Time,
    bn::{BigNum, MsbOption},
    ec::{EcGroup, EcKey},
    hash::MessageDigest,
    nid::Nid,
    pkey::PKey,
    x509::{
        extension::{BasicConstraints, KeyUsage, SubjectKeyIdentifier},
        X509NameBuilder, X509,
    },
};
use serde::Deserialize;

use super::zookeeper_secrets;
use crate::{
    cmd::system::remote::run_as_ant,
    git::GitState,
};

/// ant-notary, the fleet's CA (spire-server): its root, kept as prod's secrets, and the hosts its
/// agents join as. `docs/operating-ant-notary.md` says when to use each.
#[derive(clap::Args)]
pub struct NotaryCmd {
    #[command(subcommand)]
    action: Action,

    /// dev is `ah dev ant-notary`'s, in its container, with secrets/dev's root; prod is
    /// ant-notary's host in services.json, over SSH, with secrets-db's.
    #[arg(long, default_value = "prod", global = true)]
    env: String,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Makes the root, valid 10 years, as notary_root_key, notary_root_certificate and
    /// notary_roots, once: it refuses if there's a root already.
    MakeRoot,
    /// Makes the next root, kept as notary_next_root_key and notary_next_root_certificate, and
    /// adds its certificate to notary_roots, so everything trusts it before it signs.
    AddRoot,
    /// Makes the next root the one spire-server signs with: notary_root_key and
    /// notary_root_certificate.
    SwitchRoot,
    /// Takes a root out of notary_roots, by its subject key ID as `spire-server localauthority
    /// x509 show` prints it. It refuses the root that signs, and the next one.
    DropRoot { subject_key_id: String },
    /// Makes a single-use join token for node/<host>, valid 10 minutes, and writes it into
    /// ant-notary-agent's PERSIST_DIR on the host, where its next start joins with it, and the
    /// host's machine.<host> entry, ant-host-agent's. The host's agent from before, if any, is
    /// evicted, with its entries.
    Join { host: String },
    /// Deletes the host's entries and evicts its agent, for a host that's gone.
    Leave { host: String },
}

/// A root lives 10 years; `tls.root_expiring` warns a year ahead.
const ROOT_DAYS: u32 = 3652;

/// Long enough to deploy ant-notary-agent with, short enough to not matter once it's used.
const JOIN_TOKEN_TTL_SECONDS: &str = "600";

const ROOT_KEY: &str = "notary_root_key";
const ROOT_CERTIFICATE: &str = "notary_root_certificate";
const ROOTS: &str = "notary_roots";
const NEXT_ROOT_KEY: &str = "notary_next_root_key";
const NEXT_ROOT_CERTIFICATE: &str = "notary_next_root_certificate";

pub async fn notary(cmd: NotaryCmd) -> Result<(), anyhow::Error> {
    let root = GitState::new().context("failed to find git root")?.root;
    let env = Env::new(&cmd.env, root)?;

    match cmd.action {
        Action::MakeRoot => {
            let secrets = env.secrets()?;
            for name in [ROOT_KEY, ROOT_CERTIFICATE, ROOTS] {
                anyhow::ensure!(
                    !secrets.exists(name)?,
                    "{name} exists already: replace a root with add-root and switch-root"
                );
            }
            let (key, certificate) = make_root(&root_name(&env.name))?;
            secrets.write(ROOT_KEY, &key)?;
            secrets.write(ROOT_CERTIFICATE, &certificate)?;
            secrets.write(ROOTS, &certificate)?;
            println!(
                "Made the root {}, valid {ROOT_DAYS} days, as {ROOT_KEY}, {ROOT_CERTIFICATE} and \
                 {ROOTS}.",
                subject_key_id(&certificate)?
            );
        }
        Action::AddRoot => {
            let secrets = env.secrets()?;
            anyhow::ensure!(
                !secrets.exists(NEXT_ROOT_KEY)?,
                "{NEXT_ROOT_KEY} exists already: switch-root to it first"
            );
            let (key, certificate) = make_root(&root_name(&env.name))?;
            let roots = add_to_bundle(&secrets.read(ROOTS)?, &certificate)?;
            secrets.write(NEXT_ROOT_KEY, &key)?;
            secrets.write(NEXT_ROOT_CERTIFICATE, &certificate)?;
            secrets.write(ROOTS, &roots)?;
            println!(
                "Made the next root {} and added it to {ROOTS}. Deploy ant-notary, then \
                 `spire-server localauthority x509 prepare`.",
                subject_key_id(&certificate)?
            );
        }
        Action::SwitchRoot => {
            let secrets = env.secrets()?;
            let key = secrets.read(NEXT_ROOT_KEY)?;
            let certificate = secrets.read(NEXT_ROOT_CERTIFICATE)?;
            let next = subject_key_id(&certificate)?;
            anyhow::ensure!(
                bundle_subject_key_ids(&secrets.read(ROOTS)?)?.contains(&next),
                "{ROOTS} doesn't hold the next root {next}: add-root it first"
            );
            secrets.write(ROOT_KEY, &key)?;
            secrets.write(ROOT_CERTIFICATE, &certificate)?;
            secrets.remove(NEXT_ROOT_KEY)?;
            secrets.remove(NEXT_ROOT_CERTIFICATE)?;
            println!(
                "The root {next} signs now. Deploy ant-notary, then `spire-server localauthority \
                 x509 prepare` and `activate`."
            );
        }
        Action::DropRoot { subject_key_id: id } => {
            let secrets = env.secrets()?;
            let mut in_use = vec![subject_key_id(&secrets.read(ROOT_CERTIFICATE)?)?];
            if secrets.exists(NEXT_ROOT_CERTIFICATE)? {
                in_use.push(subject_key_id(&secrets.read(NEXT_ROOT_CERTIFICATE)?)?);
            }
            let in_use: Vec<&str> = in_use.iter().map(String::as_str).collect();
            let roots = drop_from_bundle(&secrets.read(ROOTS)?, &id, &in_use)?;
            secrets.write(ROOTS, &roots)?;
            println!(
                "Took {id} out of {ROOTS}. Deploy ant-notary, then `spire-server \
                 upstreamauthority revoke -subjectKeyID {id}`."
            );
        }
        Action::Join { host } => {
            let server = env.server()?;
            evict(&server, &host).await?;
            let token: Token = serde_json::from_str(
                &server
                    .run(&[
                        "token",
                        "generate",
                        "-spiffeID",
                        &node_id(&host),
                        "-ttl",
                        JOIN_TOKEN_TTL_SECONDS,
                        "-output",
                        "json",
                    ])
                    .await?,
            )
            .context("reading spire-server's token")?;
            let at = server.write_join_token(&host, &token.value).await?;
            server.run(&machine_entry(&host)).await?;
            println!(
                "Wrote {host}'s join token to {at}, valid {JOIN_TOKEN_TTL_SECONDS}s, and its \
                 {} entry: ant-notary-agent joins with it at its next start.",
                identity::machine_name(&host)
            );
        }
        Action::Leave { host } => {
            evict(&env.server()?, &host).await?;
            println!("{host} has no entries and no agent.");
        }
    }
    Ok(())
}

/// Deletes node/<host>'s entries, and evicts the agents they're aliases of.
async fn evict(server: &Server, host: &str) -> Result<(), anyhow::Error> {
    let entries: Entries = serde_json::from_str(
        &server
            .run(&[
                "entry",
                "show",
                "-spiffeID",
                &node_id(host),
                "-output",
                "json",
            ])
            .await?,
    )
    .context("reading spire-server's entries")?;
    for entry in entries.entries {
        server
            .run(&["entry", "delete", "-entryID", &entry.id])
            .await?;
        let agent = entry.parent_id.uri();
        // An agent that refused has already left, its entry staying behind.
        match server.run(&["agent", "evict", "-spiffeID", &agent]).await {
            Ok(_) => eprintln!("Evicted {agent}"),
            Err(e) => eprintln!("{agent} wasn't evicted: {e}"),
        }
    }
    Ok(())
}

fn node_id(host: &str) -> String {
    format!("spiffe://{}/node/{host}", identity::TRUST_DOMAIN)
}

/// spire-server's arguments for the host's machine.<host> entry: issued under the host's agent,
/// only to ant-host-agent's identity unit there.
fn machine_entry(host: &str) -> Vec<String> {
    let name = identity::machine_name(host);
    vec![
        "entry".to_string(),
        "create".to_string(),
        "-parentID".to_string(),
        node_id(host),
        "-spiffeID".to_string(),
        identity::spiffe_id(&name),
        "-dns".to_string(),
        name,
        "-selector".to_string(),
        format!("systemd:id:{}", identity::identity_unit(identity::MACHINE_SERVICE_ID)),
    ]
}

fn root_name(env: &str) -> String {
    format!(
        "ant-notary {env} root {}",
        chrono::Utc::now().format("%Y-%m-%d")
    )
}

#[derive(Deserialize)]
struct Token {
    value: String,
}

#[derive(Deserialize)]
struct Entries {
    #[serde(default)]
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    parent_id: SpiffeId,
}

#[derive(Deserialize)]
struct SpiffeId {
    trust_domain: String,
    path: String,
}

impl SpiffeId {
    fn uri(&self) -> String {
        format!("spiffe://{}{}", self.trust_domain, self.path)
    }
}

/// A root CA: its P-256 key and self-signed certificate, both PEM, valid ROOT_DAYS, as SPIRE's
/// disk upstream authority reads them.
fn make_root(common_name: &str) -> Result<(Vec<u8>, Vec<u8>), anyhow::Error> {
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1)?;
    let key = PKey::from_ec_key(EcKey::generate(&group)?)?;

    let mut name = X509NameBuilder::new()?;
    name.append_entry_by_nid(Nid::ORGANIZATIONNAME, "typesofants")?;
    name.append_entry_by_nid(Nid::COMMONNAME, common_name)?;
    let name = name.build();

    let mut serial = BigNum::new()?;
    serial.rand(127, MsbOption::MAYBE_ZERO, false)?;

    let mut builder = X509::builder()?;
    builder.set_version(2)?;
    let serial = serial.to_asn1_integer()?;
    builder.set_serial_number(&serial)?;
    builder.set_subject_name(&name)?;
    builder.set_issuer_name(&name)?;
    builder.set_pubkey(&key)?;
    let (not_before, not_after) = (
        Asn1Time::days_from_now(0)?,
        Asn1Time::days_from_now(ROOT_DAYS)?,
    );
    builder.set_not_before(&not_before)?;
    builder.set_not_after(&not_after)?;
    builder.append_extension(BasicConstraints::new().critical().ca().build()?)?;
    builder.append_extension(
        KeyUsage::new()
            .critical()
            .key_cert_sign()
            .crl_sign()
            .build()?,
    )?;
    let ski = SubjectKeyIdentifier::new().build(&builder.x509v3_context(None, None))?;
    builder.append_extension(ski)?;
    builder.sign(&key, MessageDigest::sha256())?;

    Ok((key.private_key_to_pem_pkcs8()?, builder.build().to_pem()?))
}

/// A certificate's subject key ID, lowercase hex without colons, as spire-server prints it.
fn subject_key_id(certificate_pem: &[u8]) -> Result<String, anyhow::Error> {
    of_certificate(&X509::from_pem(certificate_pem).context("reading a certificate")?)
}

fn of_certificate(certificate: &X509) -> Result<String, anyhow::Error> {
    let id = certificate
        .subject_key_id()
        .context("a root without a subject key ID")?;
    Ok(id.as_slice().iter().map(|b| format!("{b:02x}")).collect())
}

/// Each certificate's subject key ID in a PEM bundle, in order.
fn bundle_subject_key_ids(bundle: &[u8]) -> Result<Vec<String>, anyhow::Error> {
    X509::stack_from_pem(bundle)
        .context("reading notary_roots")?
        .iter()
        .map(of_certificate)
        .collect()
}

/// The bundle with the certificate after the ones it has.
fn add_to_bundle(bundle: &[u8], certificate: &[u8]) -> Result<Vec<u8>, anyhow::Error> {
    let mut roots = X509::stack_from_pem(bundle).context("reading notary_roots")?;
    let added = X509::from_pem(certificate).context("reading a certificate")?;
    let id = of_certificate(&added)?;
    for root in &roots {
        anyhow::ensure!(
            of_certificate(root)? != id,
            "notary_roots holds {id} already"
        );
    }
    roots.push(added);
    to_bundle(&roots)
}

/// The bundle without the certificate whose subject key ID is `id`, refusing the roots `in_use`:
/// the one that signs, and the next one once added.
fn drop_from_bundle(bundle: &[u8], id: &str, in_use: &[&str]) -> Result<Vec<u8>, anyhow::Error> {
    anyhow::ensure!(
        !in_use.contains(&id),
        "{id} is the root that signs, or the next one: drop only a root switched away from"
    );
    let roots = X509::stack_from_pem(bundle).context("reading notary_roots")?;
    let mut kept = Vec::new();
    for root in roots {
        if of_certificate(&root)? != id {
            kept.push(root);
        }
    }
    anyhow::ensure!(
        kept.len() < bundle_subject_key_ids(bundle)?.len(),
        "notary_roots doesn't hold {id}"
    );
    to_bundle(&kept)
}

fn to_bundle(roots: &[X509]) -> Result<Vec<u8>, anyhow::Error> {
    let mut bundle = Vec::new();
    for root in roots {
        bundle.extend(root.to_pem()?);
    }
    Ok(bundle)
}

/// Which ant-notary the tool works with.
struct Env {
    name: String,
    root: PathBuf,
}

impl Env {
    fn new(name: &str, root: PathBuf) -> Result<Self, anyhow::Error> {
        anyhow::ensure!(
            matches!(name, "dev" | "prod"),
            "ant-notary is dev's or prod's, one CA for every environment, not {name}'s"
        );
        Ok(Env {
            name: name.to_string(),
            root,
        })
    }

    fn secrets(&self) -> Result<Secrets, anyhow::Error> {
        Ok(match self.name.as_str() {
            "dev" => Secrets::Dev(self.root.join("secrets/dev")),
            _ => Secrets::Prod(zookeeper_secrets()?),
        })
    }

    fn server(&self) -> Result<Server, anyhow::Error> {
        Ok(match self.name.as_str() {
            "dev" => Server::Dev {
                agent_persist: self.root.join("projects/ant-notary-agent/dev-fs/persist"),
            },
            _ => {
                let services = Services::from_path(&self.root.join("services.json"))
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
}

/// Where the root's secrets are: secrets/dev's files, or prod's in secrets-db.
enum Secrets {
    Dev(PathBuf),
    Prod(SecretStore),
}

impl Secrets {
    fn dev_path(dir: &std::path::Path, name: &str) -> PathBuf {
        dir.join(ant_library::secret::file_name(name))
    }

    fn exists(&self, name: &str) -> Result<bool, anyhow::Error> {
        match self {
            Secrets::Dev(dir) => Ok(Self::dev_path(dir, name).exists()),
            Secrets::Prod(store) => store.exists(SecretId::new("prod", name, None)),
        }
    }

    fn read(&self, name: &str) -> Result<Vec<u8>, anyhow::Error> {
        match self {
            Secrets::Dev(dir) => {
                let path = Self::dev_path(dir, name);
                std::fs::read(&path).with_context(|| format!("reading {}", path.display()))
            }
            Secrets::Prod(store) => store.read(SecretId::new("prod", name, None)),
        }
    }

    fn write(&self, name: &str, value: &[u8]) -> Result<(), anyhow::Error> {
        match self {
            Secrets::Dev(dir) => {
                ant_zookeeper::secrets::write_private(&Self::dev_path(dir, name), value)
            }
            Secrets::Prod(store) => store
                .write(SecretId::new("prod", name, None), value)
                .map(|_| ()),
        }
    }

    fn remove(&self, name: &str) -> Result<(), anyhow::Error> {
        let path = match self {
            Secrets::Dev(dir) => Self::dev_path(dir, name),
            Secrets::Prod(store) => store.encrypted_path(SecretId::new("prod", name, None))?,
        };
        std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))
    }
}

/// spire-server's CLI: in `ah dev ant-notary`'s container, or on ant-notary's host over SSH.
enum Server {
    Dev {
        agent_persist: PathBuf,
    },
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
    async fn run<S: AsRef<str>>(&self, args: &[S]) -> Result<String, anyhow::Error> {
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
                run_as_ant(host, SPIRE_SERVER_SH, &script_args)
                    .await
                    .map_err(|e| anyhow::anyhow!("spire-server {} on {host}: {e}", args.join(" ")))
            }
        }
    }

    /// Writes `token` where `host`'s ant-notary-agent reads it, and says where.
    async fn write_join_token(&self, host: &str, token: &str) -> Result<String, anyhow::Error> {
        match self {
            Server::Dev { agent_persist } => {
                let join = agent_persist.join("join");
                let path = join.join("join_token");
                std::fs::create_dir_all(&join)?;
                ant_zookeeper::secrets::write_private(&path, token.as_bytes())?;
                Ok(path.display().to_string())
            }
            Server::Prod { .. } => {
                let at = run_as_ant(host, WRITE_JOIN_TOKEN_SH, &[token])
                    .await
                    .map_err(|e| anyhow::anyhow!("writing the join token on {host}: {e}"))?;
                Ok(format!("{host}:{}", at.trim()))
            }
        }
    }
}

#[cfg(test)]
mod test {
    use openssl::x509::X509;

    use super::{
        add_to_bundle, bundle_subject_key_ids, drop_from_bundle, make_root, subject_key_id,
        Entries, ROOT_DAYS,
    };

    #[test]
    fn make_root_is_a_p256_ca_for_ten_years_signed_by_itself() {
        let (key, certificate) = make_root("ant-notary test root").unwrap();

        let key = openssl::pkey::PKey::private_key_from_pem(&key).unwrap();
        let ec = key.ec_key().unwrap();
        assert_eq!(
            ec.group().curve_name(),
            Some(openssl::nid::Nid::X9_62_PRIME256V1)
        );
        let x509 = X509::from_pem(&certificate).unwrap();
        assert!(x509.public_key().unwrap().public_eq(&key));
        assert!(x509.verify(&key).unwrap());
        assert_eq!(
            x509.subject_name().to_der().unwrap(),
            x509.issuer_name().to_der().unwrap()
        );
        let days = x509.not_before().diff(x509.not_after()).unwrap().days;
        assert_eq!(days, ROOT_DAYS as i32);

        let text = String::from_utf8(x509.to_text().unwrap()).unwrap();
        assert!(text.contains("X509v3 Basic Constraints: critical\n                CA:TRUE"));
        assert!(
            text.contains("X509v3 Key Usage: critical\n                Certificate Sign, CRL Sign")
        );
        assert!(text.contains("CN=ant-notary test root"));
    }

    #[test]
    fn subject_key_id_is_lowercase_hex_without_colons() {
        let (_, certificate) = make_root("ant-notary test root").unwrap();

        let id = subject_key_id(&certificate).unwrap();

        assert_eq!(id.len(), 40);
        assert!(id
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    #[test]
    fn add_to_bundle_keeps_the_roots_before() {
        let (_, old) = make_root("old").unwrap();
        let (_, new) = make_root("new").unwrap();

        let bundle = add_to_bundle(&old, &new).unwrap();

        assert_eq!(
            bundle_subject_key_ids(&bundle).unwrap(),
            vec![subject_key_id(&old).unwrap(), subject_key_id(&new).unwrap()]
        );
    }

    #[test]
    fn add_to_bundle_refuses_a_root_it_has() {
        let (_, old) = make_root("old").unwrap();

        assert!(add_to_bundle(&old, &old).is_err());
    }

    #[test]
    fn drop_from_bundle_keeps_the_others() {
        let (_, old) = make_root("old").unwrap();
        let (_, new) = make_root("new").unwrap();
        let bundle = add_to_bundle(&old, &new).unwrap();
        let (old_id, new_id) = (subject_key_id(&old).unwrap(), subject_key_id(&new).unwrap());

        let dropped = drop_from_bundle(&bundle, &old_id, &[&new_id]).unwrap();

        assert_eq!(bundle_subject_key_ids(&dropped).unwrap(), vec![new_id]);
    }

    #[test]
    fn drop_from_bundle_refuses_the_signing_root() {
        let (_, old) = make_root("old").unwrap();
        let (_, new) = make_root("new").unwrap();
        let bundle = add_to_bundle(&old, &new).unwrap();
        let old_id = subject_key_id(&old).unwrap();

        assert!(drop_from_bundle(&bundle, &old_id, &[&old_id]).is_err());
    }

    #[test]
    fn drop_from_bundle_refuses_the_next_root() {
        let (_, old) = make_root("old").unwrap();
        let (_, next) = make_root("next").unwrap();
        let bundle = add_to_bundle(&old, &next).unwrap();
        let (old_id, next_id) = (
            subject_key_id(&old).unwrap(),
            subject_key_id(&next).unwrap(),
        );

        assert!(drop_from_bundle(&bundle, &next_id, &[&old_id, &next_id]).is_err());
    }

    #[test]
    fn drop_from_bundle_refuses_a_root_it_lacks() {
        let (_, old) = make_root("old").unwrap();
        let (_, other) = make_root("other").unwrap();

        let other_id = subject_key_id(&other).unwrap();
        let old_id = subject_key_id(&old).unwrap();
        assert!(drop_from_bundle(&old, &other_id, &[&old_id]).is_err());
    }

    #[test]
    fn entries_read_spire_servers_json() {
        let json = r#"{"entries":[{"admin":false,"id":"4ebbb971-e547-4b70-b977-7bf8b57835b2","parent_id":{"path":"/spire/agent/join_token/eb68a501","trust_domain":"typesofants.org"},"spiffe_id":{"path":"/node/dev","trust_domain":"typesofants.org"}}],"next_page_token":""}"#;

        let entries: Entries = serde_json::from_str(json).unwrap();

        assert_eq!(
            entries.entries[0].id,
            "4ebbb971-e547-4b70-b977-7bf8b57835b2"
        );
        assert_eq!(
            entries.entries[0].parent_id.uri(),
            "spiffe://typesofants.org/spire/agent/join_token/eb68a501"
        );
    }
}
