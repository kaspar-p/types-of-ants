//! secrets-db, ant-zookeeper's store of prod's and beta's secrets on this machine.

use std::io::{IsTerminal, Read, Write};

use ant_library::secret::format;
use ant_zookeeper::secrets::SecretId;
use anthill_manifest::{AnthillManifest, AnthillSecretFormat};
use anyhow::Context;

use super::zookeeper_secrets;
use crate::git::GitState;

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
    /// Encrypts the secret read from stdin, replacing the secret. The value must be `--format`,
    /// the format every anthill.json that names the secret declares. The first secret encrypted
    /// makes the Keychain's identity.
    Create {
        #[command(flatten)]
        secret: SecretArgs,
        /// What the value holds, like text or user_hash, as anthill.json's secrets name it.
        #[arg(long, value_parser = parse_format)]
        format: AnthillSecretFormat,
    },
    /// Writes the secret, decrypted, to stdout, for scripts like a database's connect.sh.
    Read(SecretArgs),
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

            secrets.ensure_identity()?;
            let path = secrets.write(args.id(), &value)?;
            eprintln!("Encrypted to {}", path.display());
        }
        Action::Read(args) => {
            let value = secrets.read(args.id())?;
            std::io::stdout().write_all(&value)?;
        }
        Action::PrintRecipient => println!("{}", secrets.recipient()?),
    }
    Ok(())
}

fn parse_format(name: &str) -> Result<AnthillSecretFormat, String> {
    serde_json::from_value(serde_json::Value::String(name.to_string())).map_err(|e| format!("{e}"))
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
    use anthill_manifest::AnthillSecretFormat;

    use super::check_create;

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

        assert!(err.to_string().contains("Bytes32"), "{err}");
    }

    #[test]
    fn create_refuses_a_format_an_anthill_json_declares_otherwise() {
        let err = check_create(
            AnthillSecretFormat::Text,
            b"hunter2",
            &declared(AnthillSecretFormat::UserHash),
        )
        .unwrap_err();

        assert!(err.to_string().contains("ant-on-the-web"), "{err}");
    }
}
