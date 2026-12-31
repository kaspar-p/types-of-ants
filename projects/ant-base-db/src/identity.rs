//! The database's identity, which its Postgres serves TLS with. Postgres reads its certificate files
//! only when it starts and when it reloads, and refuses a key anyone but its own user can read,
//! while ant-identity publishes the identity's files on the host as root, renewed every 2 days. So
//! the hand copies them into a directory in memory its Postgres reads them from, as Postgres's
//! user, and has Postgres reload each time new ones are published.

use std::{
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use ant_library::{
    identity::{CERTIFICATE_FILE, KEY_FILE, ROOTS_FILE},
    tls::{Files, Stamp},
};
use anyhow::Context;
use tracing::{info, warn};

use crate::state::Database;

/// How often the hand looks for renewed files: a renewal comes 45 days before the certificate
/// expires, so a minute late is nothing.
const INTERVAL: Duration = Duration::from_secs(60);

/// The hand's copies of the identity, in a directory Postgres reads from.
pub struct Copies {
    source: Files,
    dir: PathBuf,
    /// The uid and gid the copies are owned by, Postgres's, None to leave them the hand's own.
    owner: Option<(u32, u32)>,
}

impl Copies {
    pub fn new(source: Files, dir: PathBuf, owner: Option<(u32, u32)>) -> Self {
        Copies { source, dir, owner }
    }

    /// Copies the three files, from one generation, each written beside its old copy and renamed
    /// over it, readable only by their owner.
    pub fn copy(&self) -> Result<(), anyhow::Error> {
        let source = self.source.resolved()?;
        for file in [CERTIFICATE_FILE, ROOTS_FILE, KEY_FILE] {
            let from = source.dir().join(file);
            let content =
                std::fs::read(&from).with_context(|| format!("reading {}", from.display()))?;
            let to = self.dir.join(file);
            let new = self.dir.join(format!(".{file}.new"));
            write_private(&new, &content, self.owner)?;
            std::fs::rename(&new, &to)
                .with_context(|| format!("renaming {} to {}", new.display(), to.display()))?;
        }
        Ok(())
    }
}

fn write_private(
    path: &Path,
    content: &[u8],
    owner: Option<(u32, u32)>,
) -> Result<(), anyhow::Error> {
    let _ = std::fs::remove_file(path);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    file.write_all(content)
        .with_context(|| format!("writing {}", path.display()))?;
    if let Some((uid, gid)) = owner {
        std::os::unix::fs::chown(path, Some(uid), Some(gid))
            .with_context(|| format!("giving {} to {uid}:{gid}", path.display()))?;
    }
    Ok(())
}

/// Has the database read its configuration again, its certificate files with it.
pub async fn reload(database: &Database) -> Result<(), anyhow::Error> {
    let (client, connection) = database
        .config(&database.user)
        .connect(tokio_postgres::NoTls)
        .await
        .context("connecting to reload")?;
    tokio::spawn(connection);
    client
        .execute("select pg_reload_conf()", &[])
        .await
        .context("pg_reload_conf()")?;
    Ok(())
}

/// Keeps `copies` current, and the database serving them: copied whenever new files are
/// published, and reloaded until the database has read them.
pub async fn keep_forever(copies: Copies, database: Database) {
    let mut copied: Option<Stamp> = None;
    let mut unread = false;
    loop {
        match copies.source.stamp() {
            Ok(stamp) if copied.as_ref() != Some(&stamp) => match copies.copy() {
                Ok(()) => {
                    info!("Copied the identity into {}", copies.dir.display());
                    copied = Some(stamp);
                    unread = true;
                }
                Err(e) => warn!("ANT-ERR-222: can't copy the identity: {e:#}"),
            },
            Ok(_) => {}
            Err(e) => warn!("ANT-ERR-222: can't read the identity's files: {e:#}"),
        }
        if unread {
            match reload(&database).await {
                Ok(()) => unread = false,
                // At the hand's start, its database waits for the copies before it starts, and
                // reads them then.
                Err(e) => warn!("ANT-ERR-223: the database didn't reload the identity: {e:#}"),
            }
        }
        tokio::time::sleep(INTERVAL).await;
    }
}

/// `user`'s uid and gid, from an /etc/passwd.
pub fn owner_of(passwd: &str, user: &str) -> Option<(u32, u32)> {
    passwd.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        match fields.as_slice() {
            [name, _, uid, gid, ..] if *name == user => {
                Some((uid.parse().ok()?, gid.parse().ok()?))
            }
            _ => None,
        }
    })
}

#[cfg(test)]
mod test {
    use super::owner_of;

    #[test]
    fn owner_of_reads_the_users_uid_and_gid() {
        let passwd =
            "root:x:0:0:root:/root:/bin/bash\npostgres:x:999:999::/var/lib/postgresql:/bin/bash\n";

        assert_eq!(owner_of(passwd, "postgres"), Some((999, 999)));
        assert_eq!(owner_of(passwd, "ant"), None);
    }
}
