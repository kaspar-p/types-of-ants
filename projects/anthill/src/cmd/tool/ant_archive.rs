//! ant-archive's storage nodes: the secret each node lets its clients in with,
//! `ant_archive_storage_auth`, derived from the clients' own secrets, which hold the passwords.
//! Nodes outside the fleet, like hisbaan01 and alex01, get it from their owners, out of band.

use ant_library::{
    rng::{Rng, SystemRng},
    secret::format::{HostUserPassword, HostUserPasswords, Lines, UserHash, UserHashes},
};
use ant_zookeeper::secrets::SecretId;
use anyhow::Context;
use base64ct::{Base64UrlUnpadded, Encoding};
use serde::Deserialize;

use super::zookeeper_secrets;
use crate::git::GitState;

#[derive(clap::Args)]
pub struct AntArchiveCmd {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Prints the node's ant_archive_storage_auth: each client's login for the node, from its
    /// secret, with the password hashed and the namespaces clients.json grants it.
    DeriveNodeAuth {
        node: String,
        #[arg(long, default_value = "prod")]
        env: String,
    },
    /// Gives a client a new password for the node, in the client's secret, keeping its user. The
    /// node lets it in once its owner installs what derive-node-auth prints next.
    RotateNodePassword {
        node: String,
        /// The client, as clients.json names it, like ant-archive.
        #[arg(long)]
        client: String,
        #[arg(long, default_value = "prod")]
        env: String,
    },
}

/// A client of the storage nodes, from `projects/ant-archive-storage/clients.json`: the secret
/// holding its login for each node, and the namespaces it may use there.
#[derive(Deserialize)]
pub(crate) struct Client {
    pub client: String,
    pub secret: String,
    pub namespaces: Vec<String>,
}

/// Bytes in a new password: 36 characters of URL-safe base64, which has no ':'.
const PASSWORD_BYTES: usize = 27;

pub async fn ant_archive(cmd: AntArchiveCmd) -> Result<(), anyhow::Error> {
    let clients = clients()?;
    let secrets = zookeeper_secrets()?;
    match cmd.action {
        Action::DeriveNodeAuth { node, env } => {
            let logins = clients
                .iter()
                .map(|c| Ok((c, read_logins(&secrets, &env, c)?)))
                .collect::<Result<Vec<_>, anyhow::Error>>()?;
            let pairs: Vec<_> = logins.iter().map(|(c, l)| (*c, l)).collect();
            print!("{}", derive_node_auth(&node, &pairs)?);
        }
        Action::RotateNodePassword { node, client, env } => {
            let client = clients
                .iter()
                .find(|c| c.client == client)
                .with_context(|| format!("clients.json names no client {client}"))?;
            let logins = read_logins(&secrets, &env, client)?;
            let mut bytes = [0u8; PASSWORD_BYTES];
            SystemRng.fill(&mut bytes);
            let password = Base64UrlUnpadded::encode_string(&bytes);
            let rotated = with_password(&logins, &node, &client.client, &password);
            let path = secrets.write(
                SecretId::new(&env, &client.secret, None),
                rotated.to_string().as_bytes(),
            )?;
            eprintln!(
                "Wrote {}'s new password for {node} to {}: send its owner `ah tool ant-archive \
                 derive-node-auth {node}`, then deploy {}.",
                client.client,
                path.display(),
                client.client
            );
        }
    }
    Ok(())
}

fn clients() -> Result<Vec<Client>, anyhow::Error> {
    let path = GitState::new()
        .context("failed to find git root")?
        .root
        .join("projects/ant-archive-storage/clients.json");
    let file = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&file).with_context(|| format!("parsing {}", path.display()))
}

fn read_logins(
    secrets: &ant_zookeeper::secrets::SecretStore,
    env: &str,
    client: &Client,
) -> Result<HostUserPasswords, anyhow::Error> {
    Ok(secrets
        .load(SecretId::new(env, &client.secret, None))?
        .parse::<HostUserPasswords>()?)
}

/// The node's users: each client's login for it, its password hashed.
pub(crate) fn derive_node_auth(
    node: &str,
    clients: &[(&Client, &HostUserPasswords)],
) -> Result<UserHashes, anyhow::Error> {
    clients
        .iter()
        .map(|(client, logins)| {
            let login = logins
                .for_host(node)
                .with_context(|| format!("{} has no login for {node}", client.secret))?;
            Ok(UserHash::new(
                &login.user,
                &login.password,
                client.namespaces.clone(),
            ))
        })
        .collect::<Result<_, anyhow::Error>>()
        .map(Lines)
}

/// `logins` with `password` for `node`, its user kept, or the client's name for a node it had
/// no login for.
pub(crate) fn with_password(
    logins: &HostUserPasswords,
    node: &str,
    client: &str,
    password: &str,
) -> HostUserPasswords {
    let mut lines = logins.0.clone();
    match lines.iter_mut().find(|l| l.host == node) {
        Some(line) => line.password = password.to_string(),
        None => lines.push(HostUserPassword {
            host: node.to_string(),
            user: client.to_string(),
            password: password.to_string(),
        }),
    }
    Lines(lines)
}

#[cfg(test)]
mod test {
    use ant_library::secret::format::{
        HostUserPassword, HostUserPasswords, Lines, UserHash, MAIN,
    };

    use super::{derive_node_auth, with_password, Client};

    fn client(name: &str, namespaces: &[&str]) -> Client {
        Client {
            client: name.to_string(),
            secret: format!("{name}_storage_client_auths"),
            namespaces: namespaces.iter().map(|n| n.to_string()).collect(),
        }
    }

    fn logins(lines: &[(&str, &str, &str)]) -> HostUserPasswords {
        Lines(
            lines
                .iter()
                .map(|(host, user, password)| HostUserPassword {
                    host: host.to_string(),
                    user: user.to_string(),
                    password: password.to_string(),
                })
                .collect(),
        )
    }

    #[test]
    fn node_auth_is_each_clients_login_for_the_node_hashed() {
        let archive = client("ant-archive", &[MAIN]);
        let backups = client("ant-backing-it-up", &[".sys-bootstrap"]);
        let archive_logins = logins(&[
            ("antworker003", "ant-archive-username-oh", "one"),
            ("hisbaan01", "ant-archive-username-b7", "two"),
        ]);
        let backup_logins = logins(&[("hisbaan01", "ant-backing-it-up", "three")]);

        let auth = derive_node_auth(
            "hisbaan01",
            &[(&archive, &archive_logins), (&backups, &backup_logins)],
        )
        .unwrap();

        assert_eq!(
            auth,
            Lines(vec![
                UserHash::new("ant-archive-username-b7", "two", vec![MAIN.to_string()]),
                UserHash::new(
                    "ant-backing-it-up",
                    "three",
                    vec![".sys-bootstrap".to_string()]
                ),
            ])
        );
    }

    #[test]
    fn node_auth_refuses_a_node_a_client_has_no_login_for() {
        let archive = client("ant-archive", &[MAIN]);
        let archive_logins = logins(&[("antworker003", "ant-archive-username-oh", "one")]);

        let err = derive_node_auth("alex01", &[(&archive, &archive_logins)]).unwrap_err();

        assert!(
            err.to_string().contains("ant-archive_storage_client_auths"),
            "{err}"
        );
    }

    #[test]
    fn a_new_password_replaces_the_nodes_and_keeps_its_user() {
        let before = logins(&[
            ("antworker003", "ant-archive-username-oh", "one"),
            ("hisbaan01", "ant-archive-username-b7", "two"),
        ]);

        let after = with_password(&before, "hisbaan01", "ant-archive", "new");

        assert_eq!(
            after,
            logins(&[
                ("antworker003", "ant-archive-username-oh", "one"),
                ("hisbaan01", "ant-archive-username-b7", "new"),
            ])
        );
    }

    #[test]
    fn a_new_password_for_a_node_without_one_logs_in_as_the_client() {
        let before = logins(&[("antworker003", "ant-archive-username-oh", "one")]);

        let after = with_password(&before, "alex01", "ant-archive", "new");

        assert_eq!(
            after,
            logins(&[
                ("antworker003", "ant-archive-username-oh", "one"),
                ("alex01", "ant-archive", "new"),
            ])
        );
    }
}
