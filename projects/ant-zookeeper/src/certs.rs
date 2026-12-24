//! certs-db, where acme-lib keeps the ACME account's key and each certificate it issues with its
//! key. Every file is encrypted to secrets-db's identity, as `{acme-lib's name}.age`, beside but
//! apart from secrets-db.

use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

use acme_lib::persist::{Persist, PersistKey, PersistKind};

use crate::secrets::{write_private, SecretStore};

#[derive(Clone)]
pub struct CertStore {
    dir: PathBuf,
    secrets: SecretStore,
}

impl CertStore {
    /// certs-db under ant-zookeeper's `root_dir`, encrypted with `secrets`' identity.
    pub fn new(root_dir: &Path, secrets: SecretStore) -> Self {
        Self {
            dir: certs_dir(root_dir),
            secrets,
        }
    }

    /// The value's file: the name acme-lib's FilePersist gave it, encrypted.
    fn path(&self, key: &PersistKey) -> PathBuf {
        let extension = match key.kind {
            PersistKind::Certificate => "crt",
            PersistKind::PrivateKey | PersistKind::AccountPrivateKey => "key",
        };
        self.dir.join(format!("{key}.{extension}.age"))
    }
}

/// certs-db under ant-zookeeper's `root_dir`.
pub fn certs_dir(root_dir: &Path) -> PathBuf {
    root_dir.join("certs-db")
}

impl Persist for CertStore {
    fn put(&self, key: &PersistKey, value: &[u8]) -> acme_lib::Result<()> {
        let path = self.path(key);
        let ciphertext = self.secrets.encrypt(value, &path).map_err(other)?;
        write_private(&path, ciphertext.as_bytes()).map_err(other)
    }

    fn get(&self, key: &PersistKey) -> acme_lib::Result<Option<Vec<u8>>> {
        let path = self.path(key);
        let ciphertext = match std::fs::read(&path) {
            Ok(ciphertext) => ciphertext,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        self.secrets
            .decrypt(&ciphertext, &path)
            .map(Some)
            .map_err(other)
    }
}

/// An error acme-lib's Result can carry, with its causes.
fn other(e: anyhow::Error) -> acme_lib::Error {
    acme_lib::Error::Other(format!("{e:#}"))
}

#[cfg(test)]
mod tests {
    use acme_lib::persist::{Persist, PersistKey, PersistKind};
    use tempfile::TempDir;

    use crate::secrets::memory::store_with_identity;

    use super::CertStore;

    const REALM: &str = "ants@typesofants.org";

    #[test]
    fn put_is_read_back() {
        let root = TempDir::new().unwrap();
        let store = CertStore::new(root.path(), store_with_identity(root.path()));
        let key = PersistKey::new(REALM, PersistKind::PrivateKey, "*.beta.typesofants.org");

        store.put(&key, b"PRIVATE KEY").unwrap();

        assert_eq!(store.get(&key).unwrap().unwrap(), b"PRIVATE KEY");
    }

    #[test]
    fn get_of_what_was_never_put_is_none() {
        let root = TempDir::new().unwrap();
        let store = CertStore::new(root.path(), store_with_identity(root.path()));

        let key = PersistKey::new(REALM, PersistKind::AccountPrivateKey, "acme_account");

        assert_eq!(store.get(&key).unwrap(), None);
    }

    /// Each value is its own file in certs-db, under acme-lib's name for it with `.age` after, and
    /// only its ciphertext is on disk.
    #[test]
    fn put_writes_only_ciphertext_to_certs_db() {
        let root = TempDir::new().unwrap();
        let secrets = store_with_identity(root.path());
        let store = CertStore::new(root.path(), secrets.clone());
        let key = PersistKey::new(REALM, PersistKind::Certificate, "*.beta.typesofants.org");

        store.put(&key, b"CERTIFICATE").unwrap();

        let path = root.path().join("certs-db").join(format!("{key}.crt.age"));
        let on_disk = std::fs::read(&path).unwrap();
        assert!(!on_disk.windows(11).any(|w| w == b"CERTIFICATE"));
        assert_eq!(secrets.decrypt(&on_disk, &path).unwrap(), b"CERTIFICATE");
    }

    /// The keys are readable only by their owner, as acme-lib's own files were.
    #[test]
    fn put_writes_a_file_only_its_owner_reads() {
        use std::os::unix::fs::PermissionsExt;

        let root = TempDir::new().unwrap();
        let store = CertStore::new(root.path(), store_with_identity(root.path()));
        let key = PersistKey::new(REALM, PersistKind::AccountPrivateKey, "acme_account");

        store.put(&key, b"ACCOUNT KEY").unwrap();

        let path = root.path().join("certs-db").join(format!("{key}.key.age"));
        let mode = std::fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
