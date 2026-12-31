//! secrets-db, ant-zookeeper's store of prod's and beta's secrets on this machine.

use std::{
    io::{IsTerminal, Read, Write},
    sync::Arc,
};

use age::secrecy::ExposeSecret;
use ant_library::secret::format;
use ant_printing_press::routes::print::{PrintSecretRequest, PrintedSecret};
use ant_zookeeper::{
    notary,
    secrets::{SecretId, SecretStore},
};
use anthill_manifest::{AnthillManifest, AnthillSecretFormat};
use anyhow::Context;
use base64ct::{Base64, Encoding};
use chrono::{DateTime, Utc};

use super::zookeeper_secrets;
use crate::{cmd::curl::service_discovery, git::GitState};

/// secrets-db, ant-zookeeper's store of prod's and beta's secrets on this machine. A secret is
/// encrypted with age to an identity in the macOS Keychain, and decrypted only in memory, when
/// ant-zookeeper pushes it to a host.
#[derive(clap::Args)]
pub struct SecretCmd {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Encrypts the secret read from stdin, replacing the secret, and prints it on prod's
    /// ant-printing-press, the paper copy. The value must be `--format`, the format every
    /// anthill.json that names the secret declares. The first secret encrypted makes the
    /// Keychain's identity.
    Create {
        #[command(flatten)]
        secret: SecretArgs,
        /// What the value holds, like text or user_hash, as anthill.json's secrets name it.
        #[arg(long, value_parser = parse_format)]
        format: AnthillSecretFormat,
    },
    /// Writes the secret, decrypted, to stdout, for scripts like a database's connect.sh.
    Read(SecretArgs),
    /// Prints the secret on prod's ant-printing-press again, unchanged, for a receipt that
    /// didn't print, got lost or faded.
    Backup(BackupArgs),
    /// Lists the names of the environment's secrets, or with `--host` of the host's own, one a
    /// line.
    List(ListArgs),
    /// Prints the Keychain identity's public key, which secrets are encrypted to: each
    /// environment's ANT_BACKING_IT_UP_AGE_RECIPIENT, so ant-archive-db's backups are encrypted
    /// to it too.
    PrintRecipient,
}

#[derive(clap::Args)]
struct SecretArgs {
    /// The environment the secret belongs to, like beta or prod.
    environment: String,
    /// The secret's name, as an anthill.json's secrets name it.
    name: String,
    /// The host a host-specific secret is for.
    #[arg(long)]
    host: Option<String>,
}

#[derive(clap::Args)]
struct ListArgs {
    /// The environment, like beta or prod.
    environment: String,
    /// The host whose host-specific secrets to list.
    #[arg(long)]
    host: Option<String>,
}

#[derive(clap::Args)]
struct BackupArgs {
    /// The environment the secret belongs to, like beta or prod.
    #[arg(required_unless_present = "identity")]
    environment: Option<String>,
    /// The secret's name, as an anthill.json's secrets name it.
    #[arg(required_unless_present = "identity")]
    name: Option<String>,
    /// The host a host-specific secret is for.
    #[arg(long)]
    host: Option<String>,
    /// Prints the Keychain's identity instead, in plaintext: it decrypts every secret and every
    /// ant-archive-db backup.
    #[arg(long, conflicts_with_all = ["environment", "name", "host"])]
    identity: bool,
}

impl SecretArgs {
    fn id(&self) -> SecretId<'_> {
        SecretId::new(&self.environment, &self.name, self.host.as_deref())
    }
}

pub async fn secret(cmd: SecretCmd) -> Result<(), anyhow::Error> {
    let secrets = zookeeper_secrets()?;
    match cmd.action {
        Action::Create {
            secret: args,
            format,
        } => {
            let mut stdin = std::io::stdin();
            if stdin.is_terminal() {
                eprintln!("Type or paste the secret, then Ctrl-D:");
            }
            let mut value = vec![];
            stdin
                .read_to_end(&mut value)
                .context("reading the secret")?;
            anyhow::ensure!(!value.is_empty(), "the secret on stdin is empty");
            check_create(format, &value, &declared_formats(&args.name)?)?;

            create(&secrets, &ProdPress, args.id(), format, &value).await?;
        }
        Action::Read(args) => {
            let value = secrets.read(args.id())?;
            std::io::stdout().write_all(&value)?;
        }
        Action::Backup(args) => {
            let receipt = match (args.identity, args.environment, args.name) {
                (true, ..) => identity_receipt(&secrets)?,
                (false, Some(environment), Some(name)) => {
                    let format = declared_formats(&name)?.first().map(|(_, f)| *f);
                    let id = SecretId::new(&environment, &name, args.host.as_deref());
                    receipt(&secrets, id, format)?
                }
                _ => anyhow::bail!("name a secret, or --identity"),
            };
            ProdPress.print(&receipt).await?;
        }
        Action::List(args) => {
            for name in secrets.list(&args.environment, args.host.as_deref())? {
                println!("{name}");
            }
        }
        Action::PrintRecipient => println!("{}", secrets.recipient()?),
    }
    Ok(())
}

/// Encrypts `value` as the secret `id`, then prints it. A secret that didn't print is still
/// encrypted, with a warning naming the `backup` that prints it.
async fn create(
    secrets: &SecretStore,
    press: &impl Press,
    id: SecretId<'_>,
    format: AnthillSecretFormat,
    value: &[u8],
) -> Result<(), anyhow::Error> {
    secrets.ensure_identity()?;
    let path = secrets.write(id, value)?;
    eprintln!("Encrypted to {}", path.display());

    let printed = match receipt(secrets, id, Some(format)) {
        Ok(receipt) => press.print(&receipt).await,
        Err(e) => Err(e),
    };
    match printed {
        Ok(()) => eprintln!("Printed on ant-printing-press"),
        Err(e) => {
            let host = id.host.map(|h| format!(" --host {h}")).unwrap_or_default();
            eprintln!(
                "Warning: not printed: {e:#}\nPrint it with `ah tool secret backup {} {}{host}`",
                id.environment, id.name
            );
        }
    }
    Ok(())
}

/// Prints receipts.
trait Press {
    async fn print(&self, receipt: &PrintSecretRequest) -> Result<(), anyhow::Error>;
}

/// prod's ant-printing-press, the only one with a printer, called as the person at the laptop.
struct ProdPress;

impl Press for ProdPress {
    async fn print(&self, receipt: &PrintSecretRequest) -> Result<(), anyhow::Error> {
        let sd = service_discovery("prod").await?;
        let files = notary::person_files(&GitState::new()?.root).await?;
        ant_library::http::Client::new(Arc::new(sd), "ant-printing-press", Some(files))
            .post("/print/secret")
            .await?
            .json(receipt)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}

/// The secret `id` as secrets-db holds it, on a receipt: `format` when an anthill.json declares
/// one, and when it was written.
fn receipt(
    secrets: &SecretStore,
    id: SecretId,
    format: Option<AnthillSecretFormat>,
) -> Result<PrintSecretRequest, anyhow::Error> {
    let value = secrets.read(id)?;
    let path = secrets.encrypted_path(id)?;
    let created: DateTime<Utc> = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .with_context(|| format!("when {} was written", path.display()))?
        .into();
    Ok(PrintSecretRequest {
        secret: PrintedSecret::Stored {
            environment: id.environment.to_string(),
            name: id.name.to_string(),
            host: id.host.map(str::to_string),
            format: format.map(format_name).transpose()?,
            created,
        },
        key: key(&secrets.recipient()?.to_string()),
        value: Base64::encode_string(&value),
    })
}

/// The Keychain's identity on a receipt, in plaintext.
fn identity_receipt(secrets: &SecretStore) -> Result<PrintSecretRequest, anyhow::Error> {
    let identity = secrets.identity()?;
    Ok(PrintSecretRequest {
        secret: PrintedSecret::Identity,
        key: key(&identity.to_public().to_string()),
        value: Base64::encode_string(identity.to_string().expose_secret().as_bytes()),
    })
}

/// The first 8 hex digits of the public key's sha256. The key itself is about 1,960 characters,
/// over 60 lines of a receipt; this is enough to match receipts to the identity they go with.
fn key(recipient: &str) -> String {
    openssl::sha::sha256(recipient.as_bytes())[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The format's name, as anthill.json's secrets write it.
fn format_name(format: AnthillSecretFormat) -> Result<String, anyhow::Error> {
    match serde_json::to_value(format)? {
        serde_json::Value::String(name) => Ok(name),
        other => anyhow::bail!("{format:?} is named {other}"),
    }
}

fn parse_format(name: &str) -> Result<AnthillSecretFormat, String> {
    serde_json::from_value(serde_json::Value::String(name.to_string()))
        .map_err(|e| ant_library::errors::chain(&e))
}

/// Each project whose anthill.json names the secret, with the format it declares.
fn declared_formats(name: &str) -> Result<Vec<(String, AnthillSecretFormat)>, anyhow::Error> {
    let projects = GitState::new()
        .context("failed to find git root")?
        .root
        .join("projects");
    let mut declared = vec![];
    for entry in std::fs::read_dir(&projects)? {
        let manifest_path = entry?.path().join("anthill.json");
        if !manifest_path.exists() {
            continue;
        }
        let manifest = AnthillManifest::from_file(&manifest_path)
            .with_context(|| format!("reading {}", manifest_path.display()))?;
        declared.extend(
            manifest
                .secrets
                .iter()
                .filter(|s| s.name == name)
                .map(|s| (manifest.project.clone(), s.format)),
        );
    }
    Ok(declared)
}

/// A secret is created only as the format every anthill.json naming it declares, and only with
/// a value of that format.
fn check_create(
    format: AnthillSecretFormat,
    value: &[u8],
    declared: &[(String, AnthillSecretFormat)],
) -> Result<(), anyhow::Error> {
    if let Some((project, other)) = declared.iter().find(|(_, d)| *d != format) {
        anyhow::bail!("{project}'s anthill.json declares the secret {other:?}, not {format:?}");
    }
    format::validate(format, value).with_context(|| format!("the value isn't {format:?}"))
}

#[cfg(test)]
mod test {
    use std::{path::Path, sync::Arc};

    use age::secrecy::ExposeSecret;
    use ant_library_test::axum_test_client::TestClient;
    use ant_printing_press::{
        make_routes,
        roll::{ReceiptFile, Roll},
        routes::print::PrintSecretRequest,
        state::AntPrintingPressState,
    };
    use ant_zookeeper::secrets::{memory::store_with_identity, SecretId};
    use anthill_manifest::AnthillSecretFormat;
    use tempfile::TempDir;

    use super::{check_create, create, identity_receipt, Press};

    /// ant-printing-press's routes, printing on `roll`.
    struct TestPress(TestClient);

    impl TestPress {
        async fn new(roll: ReceiptFile) -> Self {
            let roll: Arc<dyn Roll> = Arc::new(roll);
            Self(TestClient::new(make_routes(&AntPrintingPressState { roll }).unwrap()).await)
        }
    }

    impl Press for TestPress {
        async fn print(&self, receipt: &PrintSecretRequest) -> Result<(), anyhow::Error> {
            let res = self.0.post("/print/secret").json(receipt).send().await;
            anyhow::ensure!(res.status().is_success(), "answered {}", res.status());
            Ok(())
        }
    }

    fn printed(receipts: &Path) -> String {
        std::fs::read_to_string(receipts).unwrap()
    }

    const JWT: SecretId = SecretId {
        environment: "prod",
        name: "jwt",
        host: None,
    };

    #[tokio::test]
    async fn create_prints_the_secret() {
        let dir = TempDir::new().unwrap();
        let secrets = store_with_identity(dir.path());
        let receipts = dir.path().join("receipts");
        let press = TestPress::new(ReceiptFile::new(receipts.clone())).await;

        create(
            &secrets,
            &press,
            JWT,
            AnthillSecretFormat::Text,
            b"hunter2\n",
        )
        .await
        .unwrap();

        let printed = printed(&receipts);
        assert!(printed.contains("name:    jwt\n"), "{printed}");
        assert!(printed.contains("format:  text\n"), "{printed}");
        assert!(printed.contains("\nhunter2\n"), "{printed}");
    }

    /// The paper is a copy: a secret the printer can't print is encrypted all the same.
    #[tokio::test]
    async fn create_encrypts_a_secret_that_didnt_print() {
        let dir = TempDir::new().unwrap();
        let secrets = store_with_identity(dir.path());
        let receipts = dir.path().join("receipts");
        let press = TestPress::new(ReceiptFile::out_of_paper(receipts.clone())).await;

        create(
            &secrets,
            &press,
            JWT,
            AnthillSecretFormat::Text,
            b"hunter2\n",
        )
        .await
        .unwrap();

        assert_eq!(secrets.read(JWT).unwrap(), b"hunter2\n");
        assert!(!printed(&receipts).contains("hunter2"));
    }

    /// A secret's receipt shows the identity it's encrypted to, as the identity's receipt does.
    #[tokio::test]
    async fn identity_receipt_has_the_key_of_its_secrets() {
        let dir = TempDir::new().unwrap();
        let secrets = store_with_identity(dir.path());
        let receipts = dir.path().join("receipts");
        let press = TestPress::new(ReceiptFile::new(receipts.clone())).await;

        create(
            &secrets,
            &press,
            JWT,
            AnthillSecretFormat::Text,
            b"hunter2\n",
        )
        .await
        .unwrap();
        press
            .print(&identity_receipt(&secrets).unwrap())
            .await
            .unwrap();

        let printed = printed(&receipts);
        let keys: Vec<&str> = printed.lines().filter(|l| l.starts_with("key:")).collect();
        assert_eq!(keys.len(), 2, "{printed}");
        assert_eq!(keys[0], keys[1]);
        let identity = secrets.identity().unwrap().to_string();
        let first_line = &identity.expose_secret()[..32];
        assert!(printed.contains(&format!("\n{first_line}\n")), "{printed}");
    }

    fn declared(format: AnthillSecretFormat) -> Vec<(String, AnthillSecretFormat)> {
        vec![("ant-on-the-web".to_string(), format)]
    }

    #[test]
    fn create_takes_a_declared_secret_in_its_format() {
        assert!(check_create(
            AnthillSecretFormat::Text,
            b"hunter2\n",
            &declared(AnthillSecretFormat::Text)
        )
        .is_ok());
    }

    /// Secrets only the laptop reads, like ah's own tokens, are in no anthill.json.
    #[test]
    fn create_takes_an_undeclared_secret_in_its_format() {
        assert!(check_create(AnthillSecretFormat::Text, b"hunter2\n", &[]).is_ok());
    }

    #[test]
    fn create_refuses_a_value_that_isnt_its_format() {
        let err = check_create(AnthillSecretFormat::Bytes32, b"hunter2", &[]).unwrap_err();

        assert!(format!("{err:#}").contains("Bytes32"), "{err:#}");
    }

    #[test]
    fn create_refuses_a_format_an_anthill_json_declares_otherwise() {
        let err = check_create(
            AnthillSecretFormat::Text,
            b"hunter2",
            &declared(AnthillSecretFormat::UserHash),
        )
        .unwrap_err();

        assert!(format!("{err:#}").contains("ant-on-the-web"), "{err:#}");
    }
}
