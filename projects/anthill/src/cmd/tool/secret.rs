//! secrets-db, ant-zookeeper's store of prod's and beta's secrets on this machine.

use std::io::{IsTerminal, Read, Write};

use ant_zookeeper::secrets::SecretId;
use anyhow::Context;

use super::zookeeper_secrets;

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
    /// Encrypts the secret read from stdin, replacing the secret and removing its plaintext file.
    /// The first secret encrypted makes the Keychain's identity.
    Create(SecretArgs),
    /// Writes the secret, decrypted, to stdout, for scripts like a database's connect.sh.
    Read(SecretArgs),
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
        Action::Create(args) => {
            let mut stdin = std::io::stdin();
            if stdin.is_terminal() {
                eprintln!("Type or paste the secret, then Ctrl-D:");
            }
            let mut value = vec![];
            stdin
                .read_to_end(&mut value)
                .context("reading the secret")?;
            anyhow::ensure!(!value.is_empty(), "the secret on stdin is empty");

            secrets.ensure_identity()?;
            let path = secrets.write(args.id(), &value)?;
            eprintln!("Encrypted to {}", path.display());
        }
        Action::Read(args) => {
            let value = secrets.read(args.id())?;
            std::io::stdout().write_all(&value)?;
        }
    }
    Ok(())
}
