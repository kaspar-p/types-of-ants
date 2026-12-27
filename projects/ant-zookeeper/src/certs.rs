//! certs-db, where ant-zookeeper keeps its ACME account, which it asks Let's Encrypt for the
//! gateway's certificate with. The account is encrypted to secrets-db's identity, beside but apart
//! from secrets-db.

use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

use instant_acme::AccountCredentials;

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

    /// The ACME account's file: its credentials as JSON, encrypted.
    fn account_path(&self) -> PathBuf {
        self.dir.join("acme-account.json.age")
    }

    /// The ACME account, none before the first certificate is asked for.
    pub fn account(&self) -> Result<Option<AccountCredentials>, anyhow::Error> {
        let path = self.account_path();
        let ciphertext = match std::fs::read(&path) {
            Ok(ciphertext) => ciphertext,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let json = self.secrets.decrypt(&ciphertext, &path)?;
        Ok(Some(serde_json::from_slice(&json)?))
    }

    /// Keep `credentials` as the ACME account, replacing any before.
    pub fn save_account(&self, credentials: &AccountCredentials) -> Result<(), anyhow::Error> {
        let path = self.account_path();
        let ciphertext = self
            .secrets
            .encrypt(&serde_json::to_vec(credentials)?, &path)?;
        write_private(&path, ciphertext.as_bytes())
    }
}

/// certs-db under ant-zookeeper's `root_dir`.
pub fn certs_dir(root_dir: &Path) -> PathBuf {
    root_dir.join("certs-db")
}

#[cfg(test)]
mod tests {
    use base64ct::{Base64UrlUnpadded, Encoding};
    use instant_acme::{AccountCredentials, Key};
    use tempfile::TempDir;

    use crate::secrets::memory::store_with_identity;

    use super::CertStore;

    /// An account as instant-acme serializes one, with a key of its own.
    fn credentials() -> AccountCredentials {
        let (_, key) = Key::generate_pkcs8().unwrap();
        serde_json::from_value(serde_json::json!({
            "id": "https://acme-staging-v02.api.letsencrypt.org/acme/acct/1",
            "key_pkcs8": Base64UrlUnpadded::encode_string(key.secret_pkcs8_der()),
            "directory": "https://acme-staging-v02.api.letsencrypt.org/directory",
        }))
        .unwrap()
    }

    fn json(credentials: &AccountCredentials) -> serde_json::Value {
        serde_json::to_value(credentials).unwrap()
    }

    #[test]
    fn save_account_is_read_back() {
        let root = TempDir::new().unwrap();
        let store = CertStore::new(root.path(), store_with_identity(root.path()));
        let account = credentials();

        store.save_account(&account).unwrap();

        assert_eq!(json(&store.account().unwrap().unwrap()), json(&account));
    }

    #[test]
    fn account_before_one_is_saved_is_none() {
        let root = TempDir::new().unwrap();
        let store = CertStore::new(root.path(), store_with_identity(root.path()));

        assert!(store.account().unwrap().is_none());
    }

    #[test]
    fn save_account_replaces_the_one_before() {
        let root = TempDir::new().unwrap();
        let store = CertStore::new(root.path(), store_with_identity(root.path()));
        store.save_account(&credentials()).unwrap();
        let account = credentials();

        store.save_account(&account).unwrap();

        assert_eq!(json(&store.account().unwrap().unwrap()), json(&account));
    }

    /// The account's key is in certs-db only as ciphertext.
    #[test]
    fn save_account_writes_only_ciphertext_to_certs_db() {
        let root = TempDir::new().unwrap();
        let secrets = store_with_identity(root.path());
        let store = CertStore::new(root.path(), secrets.clone());
        let account = credentials();

        store.save_account(&account).unwrap();

        let path = root.path().join("certs-db").join("acme-account.json.age");
        let on_disk = std::fs::read(&path).unwrap();
        let key = json(&account)["key_pkcs8"].as_str().unwrap().to_string();
        assert!(!on_disk.windows(key.len()).any(|w| w == key.as_bytes()));
        assert_eq!(
            secrets.decrypt(&on_disk, &path).unwrap(),
            serde_json::to_vec(&account).unwrap()
        );
    }

    /// The account's key is readable only by its owner.
    #[test]
    fn save_account_writes_a_file_only_its_owner_reads() {
        use std::os::unix::fs::PermissionsExt;

        let root = TempDir::new().unwrap();
        let store = CertStore::new(root.path(), store_with_identity(root.path()));

        store.save_account(&credentials()).unwrap();

        let path = root.path().join("certs-db").join("acme-account.json.age");
        let mode = std::fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
