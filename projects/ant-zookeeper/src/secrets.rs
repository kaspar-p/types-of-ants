//! secrets-db, the laptop's store of every environment's secrets. A secret is written encrypted
//! with age, as `{name}.secret.age`, to the identity in the macOS Keychain, and decrypted in
//! memory only when it's used. A plaintext `{name}.secret` is still read, until every secret is
//! encrypted.

use std::{
    fs::OpenOptions,
    io::{ErrorKind, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};

use age::{pq::Identity, secrecy::ExposeSecret};
use ant_library::path_component::is_path_component;
use anyhow::Context;

use crate::fs::secret_file_name;

/// Where secrets-db's age identity is kept.
pub trait IdentityStore: Send + Sync {
    /// The identity, or None when none was ever stored.
    fn get(&self) -> Result<Option<Identity>, anyhow::Error>;

    /// Store `identity`. Refuses to replace one that's already stored: every secret encrypted to
    /// it would be lost.
    fn put(&self, identity: &Identity) -> Result<(), anyhow::Error>;
}

/// A generic password in a macOS keychain, read and written through `/usr/bin/security`, which
/// the item trusts, so reading it never asks for the login password while the keychain is
/// unlocked.
pub struct Keychain {
    service: String,
    account: String,
    /// The keychain file, the user's default keychain when None.
    keychain: Option<PathBuf>,
}

/// The Keychain item holding secrets-db's identity.
const KEYCHAIN_SERVICE: &str = "typesofants-secrets-db";
const KEYCHAIN_ACCOUNT: &str = "age-identity";
const SECURITY: &str = "/usr/bin/security";

impl Keychain {
    /// secrets-db's identity, in the user's default keychain.
    pub fn secrets_db() -> Self {
        Self {
            service: KEYCHAIN_SERVICE.to_string(),
            account: KEYCHAIN_ACCOUNT.to_string(),
            keychain: None,
        }
    }

    /// An item in the keychain file `keychain`.
    pub fn new(service: &str, account: &str, keychain: Option<PathBuf>) -> Self {
        Self {
            service: service.to_string(),
            account: account.to_string(),
            keychain,
        }
    }
}

/// `security`'s exit status when the item doesn't exist, errSecItemNotFound.
const SECURITY_ITEM_NOT_FOUND: i32 = 44;

impl IdentityStore for Keychain {
    fn get(&self) -> Result<Option<Identity>, anyhow::Error> {
        let mut command = Command::new(SECURITY);
        command
            .args(["find-generic-password", "-s", &self.service])
            .args(["-a", &self.account, "-w"]);
        if let Some(keychain) = &self.keychain {
            command.arg(keychain);
        }
        let output = command.output().context("run security")?;
        match output.status.code() {
            Some(0) => {}
            Some(SECURITY_ITEM_NOT_FOUND) => return Ok(None),
            _ => anyhow::bail!(
                "security find-generic-password {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        }
        let identity = String::from_utf8(output.stdout).context("the identity isn't text")?;
        let identity = identity
            .trim()
            .parse::<Identity>()
            .map_err(|e| anyhow::anyhow!("the Keychain's {} isn't an age identity: {e}", self.service))?;
        Ok(Some(identity))
    }

    fn put(&self, identity: &Identity) -> Result<(), anyhow::Error> {
        anyhow::ensure!(
            self.get()?.is_none(),
            "the Keychain already has an identity for {}, and every secret encrypted to it would \
             be lost",
            self.service
        );

        // Its commands come on stdin, so the identity is never on a command line other processes
        // can read. An age identity is only [A-Z0-9-], it needs no quoting.
        let mut command = format!(
            "add-generic-password -s \"{}\" -a \"{}\" -T {SECURITY} -w {}",
            self.service,
            self.account,
            identity.to_string().expose_secret()
        );
        if let Some(keychain) = &self.keychain {
            command.push_str(&format!(" \"{}\"", keychain.display()));
        }
        command.push('\n');
        let mut child = Command::new(SECURITY)
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("run security")?;
        child
            .stdin
            .take()
            .expect("stdin is piped")
            .write_all(command.as_bytes())?;
        let output = child.wait_with_output()?;

        // `security -i` exits 0 whether its commands worked or not: read it back.
        let stored = self.get()?.with_context(|| {
            format!(
                "security stored no identity: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )
        })?;
        anyhow::ensure!(
            stored.to_string().expose_secret() == identity.to_string().expose_secret(),
            "the Keychain holds another identity than the one stored"
        );
        Ok(())
    }
}

/// Which secret: `name` in `environment`, or the one `host` gets when it's host-specific.
#[derive(Debug, Clone, Copy)]
pub struct SecretId<'a> {
    pub environment: &'a str,
    pub name: &'a str,
    pub host: Option<&'a str>,
}

impl<'a> SecretId<'a> {
    pub fn new(environment: &'a str, name: &'a str, host: Option<&'a str>) -> Self {
        Self {
            environment,
            name,
            host,
        }
    }
}

#[derive(Clone)]
pub struct SecretStore {
    root_dir: PathBuf,
    identities: Arc<dyn IdentityStore>,
}

impl SecretStore {
    /// The secrets-db under ant-zookeeper's `root_dir`, encrypted to the identity in
    /// `identities`.
    pub fn new(root_dir: PathBuf, identities: Arc<dyn IdentityStore>) -> Self {
        Self {
            root_dir,
            identities,
        }
    }

    fn secrets_dir(&self) -> PathBuf {
        self.root_dir.join("secrets-db")
    }

    /// The directory holding the secret, each part of its id checked to be a single path
    /// component, so an id can't point anywhere else in the filesystem.
    fn dir(&self, id: SecretId) -> Result<PathBuf, anyhow::Error> {
        let parts = [
            ("environment", Some(id.environment)),
            ("name", Some(id.name)),
            ("host", id.host),
        ];
        for (field, value) in parts {
            if let Some(value) = value {
                anyhow::ensure!(
                    is_path_component(value),
                    "invalid secret {field} [{value}], must only contain [A-Za-z0-9._-] and not '..'"
                );
            }
        }
        let dir = self.secrets_dir().join(id.environment);
        Ok(match id.host {
            Some(host) => dir.join("hosts").join(host),
            None => dir,
        })
    }

    /// The secret's encrypted file, which `write` writes.
    pub fn encrypted_path(&self, id: SecretId) -> Result<PathBuf, anyhow::Error> {
        Ok(self.dir(id)?.join(encrypted_file_name(id.name)))
    }

    /// The secret's plaintext file, which is still read until it's encrypted.
    pub fn plaintext_path(&self, id: SecretId) -> Result<PathBuf, anyhow::Error> {
        Ok(self.dir(id)?.join(secret_file_name(id.name)))
    }

    fn identity(&self) -> Result<Identity, anyhow::Error> {
        self.identities.get()?.context(
            "no age identity for secrets-db in the Keychain: secrets are encrypted to the \
             identity on the machine that encrypted them",
        )
    }

    /// The secret's value, decrypted.
    pub fn read(&self, id: SecretId) -> Result<Vec<u8>, anyhow::Error> {
        let encrypted = self.encrypted_path(id)?;
        let plaintext = self.plaintext_path(id)?;
        match (encrypted.exists(), plaintext.exists()) {
            (true, true) => anyhow::bail!(
                "both {} and {} exist, remove the one that isn't current",
                encrypted.display(),
                plaintext.display()
            ),
            (true, false) => {
                let ciphertext = std::fs::read(&encrypted)
                    .with_context(|| format!("read {}", encrypted.display()))?;
                let identity = self.identity()?;
                age::decrypt(&identity, &ciphertext)
                    .with_context(|| format!("decrypt {}", encrypted.display()))
            }
            (false, true) => {
                std::fs::read(&plaintext).with_context(|| format!("read {}", plaintext.display()))
            }
            (false, false) => anyhow::bail!(
                "no secret at {} or {}",
                encrypted.display(),
                plaintext.display()
            ),
        }
    }

    /// Whether the secret exists, encrypted or not.
    pub fn exists(&self, id: SecretId) -> Result<bool, anyhow::Error> {
        Ok(self.encrypted_path(id)?.exists() || self.plaintext_path(id)?.exists())
    }

    /// Write the secret encrypted, replacing it and removing its plaintext file. Returns where
    /// it's written.
    pub fn write(&self, id: SecretId, value: &[u8]) -> Result<PathBuf, anyhow::Error> {
        let path = self.encrypted_path(id)?;
        let identity = self.identity()?;
        let ciphertext = age::encrypt_and_armor(&identity.to_public(), value)
            .with_context(|| format!("encrypt {}", path.display()))?;

        let dir = path.parent().expect("a secret is in a directory");
        std::fs::create_dir_all(dir)?;
        // A reader never sees a half-written secret.
        let tmp = dir.join(format!(".{}.tmp", encrypted_file_name(id.name)));
        {
            let mut file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)
                .with_context(|| format!("open {}", tmp.display()))?;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            file.write_all(ciphertext.as_bytes())?;
            file.sync_all()?;
        }
        std::fs::rename(&tmp, &path)?;

        let plaintext = self.plaintext_path(id)?;
        match std::fs::remove_file(&plaintext) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                return Err(e).with_context(|| format!("remove {}", plaintext.display()));
            }
        }
        Ok(path)
    }

    /// Make secrets-db's identity when it has none and no secret is encrypted yet, so the first
    /// encrypted secret needs no other step. With encrypted secrets and no identity, the identity
    /// was lost or this is another machine: a new one couldn't read them, so it refuses.
    pub fn ensure_identity(&self) -> Result<(), anyhow::Error> {
        if self.identities.get()?.is_some() {
            return Ok(());
        }
        let encrypted = encrypted_files(&self.secrets_dir())?;
        if let Some(first) = encrypted.first() {
            anyhow::bail!(
                "no age identity for secrets-db in the Keychain, but {} secrets are encrypted to \
                 one, like {}: bring the identity over from the machine that has it",
                encrypted.len(),
                first.display()
            );
        }
        self.identities.put(&Identity::generate())
    }
}

fn encrypted_file_name(name: &str) -> String {
    format!("{}.age", secret_file_name(name))
}

/// Every encrypted secret under `dir`.
fn encrypted_files(dir: &Path) -> Result<Vec<PathBuf>, anyhow::Error> {
    let mut found = vec![];
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(found),
        Err(e) => return Err(e).with_context(|| format!("read {}", dir.display())),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            found.extend(encrypted_files(&path)?);
        } else if path.to_string_lossy().ends_with(".secret.age") {
            found.push(path);
        }
    }
    Ok(found)
}

/// An identity store in memory, for the crate's tests.
#[cfg(test)]
pub(crate) mod memory {
    use std::{path::Path, sync::Arc, sync::Mutex};

    use age::pq::Identity;

    use super::{IdentityStore, SecretStore};

    #[derive(Default)]
    pub(crate) struct MemoryIdentities(Mutex<Option<Identity>>);

    impl IdentityStore for MemoryIdentities {
        fn get(&self) -> Result<Option<Identity>, anyhow::Error> {
            Ok(self.0.lock().unwrap().clone())
        }

        fn put(&self, identity: &Identity) -> Result<(), anyhow::Error> {
            let mut stored = self.0.lock().unwrap();
            anyhow::ensure!(stored.is_none(), "an identity is already stored");
            *stored = Some(identity.clone());
            Ok(())
        }
    }

    /// The secrets-db under `root`, with an identity.
    pub(crate) fn store_with_identity(root: &Path) -> SecretStore {
        let identities = MemoryIdentities::default();
        identities.put(&Identity::generate()).unwrap();
        SecretStore::new(root.to_path_buf(), Arc::new(identities))
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn store_with_identity(root: &TempDir) -> SecretStore {
        memory::store_with_identity(root.path())
    }

    fn store_without_identity(root: &TempDir) -> SecretStore {
        SecretStore::new(
            root.path().to_path_buf(),
            Arc::new(memory::MemoryIdentities::default()),
        )
    }

    const JWT: SecretId = SecretId {
        environment: "beta",
        name: "jwt",
        host: None,
    };

    fn plaintext(root: &TempDir, relative: &str, value: &[u8]) {
        let path = root.path().join("secrets-db").join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, value).unwrap();
    }

    #[test]
    fn write_is_read_back() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);

        store.write(JWT, b"hunter2\n").unwrap();

        assert_eq!(store.read(JWT).unwrap(), b"hunter2\n");
    }

    #[test]
    fn write_never_puts_the_value_on_disk() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);

        let path = store.write(JWT, b"hunter2").unwrap();

        assert_eq!(
            path,
            root.path().join("secrets-db/beta/jwt.secret.age"),
            "an encrypted secret is named for its plaintext one"
        );
        let on_disk = std::fs::read_to_string(&path).unwrap();
        assert!(on_disk.starts_with("-----BEGIN AGE ENCRYPTED FILE-----"));
        assert!(!on_disk.contains("hunter2"));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(leftovers, vec!["jwt.secret.age"]);
    }

    /// Encrypted for a hybrid of ML-KEM-768 and X25519, so a secret recorded today can't be
    /// decrypted by a quantum computer later.
    #[test]
    fn write_encrypts_to_a_hybrid_post_quantum_recipient() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);

        let path = store.write(JWT, b"hunter2").unwrap();

        let mut binary = vec![];
        std::io::Read::read_to_end(
            &mut age::armor::ArmoredReader::new(std::fs::File::open(path).unwrap()),
            &mut binary,
        )
        .unwrap();
        let header = String::from_utf8_lossy(&binary);
        assert!(header.contains("\n-> mlkem768x25519 "), "{header}");
        assert!(!header.contains("\n-> X25519 "), "{header}");
    }

    #[test]
    fn write_replaces_the_plaintext_secret() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);
        plaintext(&root, "beta/jwt.secret", b"old");

        store.write(JWT, b"new").unwrap();

        assert!(!root.path().join("secrets-db/beta/jwt.secret").exists());
        assert_eq!(store.read(JWT).unwrap(), b"new");
    }

    #[test]
    fn write_replaces_an_encrypted_secret() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);
        store.write(JWT, b"old").unwrap();

        store.write(JWT, b"new").unwrap();

        assert_eq!(store.read(JWT).unwrap(), b"new");
    }

    #[test]
    fn read_falls_back_to_a_plaintext_secret() {
        let root = TempDir::new().unwrap();
        plaintext(&root, "beta/jwt.secret", b"hunter2");

        // Plaintext needs no identity: prod's secrets work before it has one.
        assert_eq!(
            store_without_identity(&root).read(JWT).unwrap(),
            b"hunter2"
        );
    }

    #[test]
    fn read_refuses_a_secret_that_is_both_encrypted_and_plaintext() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);
        store.write(JWT, b"encrypted").unwrap();
        plaintext(&root, "beta/jwt.secret", b"written after");

        let err = store.read(JWT).unwrap_err().to_string();

        assert!(err.contains("jwt.secret.age"), "{err}");
        assert!(err.contains("jwt.secret "), "{err}");
    }

    #[test]
    fn read_of_an_encrypted_secret_without_an_identity_says_so() {
        let root = TempDir::new().unwrap();
        store_with_identity(&root).write(JWT, b"hunter2").unwrap();

        let err = store_without_identity(&root).read(JWT).unwrap_err();

        assert!(format!("{err:#}").contains("no age identity"), "{err:#}");
    }

    #[test]
    fn read_of_a_missing_secret_names_where_it_looked() {
        let root = TempDir::new().unwrap();

        let err = store_with_identity(&root).read(JWT).unwrap_err().to_string();

        assert!(err.contains("beta/jwt.secret"), "{err}");
    }

    #[test]
    fn host_specific_secrets_are_the_hosts_own() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);
        let on_002 = SecretId::new("beta", "storage_auth", Some("antworker002"));
        let on_003 = SecretId::new("beta", "storage_auth", Some("antworker003"));

        let path = store.write(on_002, b"two").unwrap();
        plaintext(&root, "beta/hosts/antworker003/storage_auth.secret", b"three");

        assert_eq!(
            path,
            root.path()
                .join("secrets-db/beta/hosts/antworker002/storage_auth.secret.age")
        );
        assert_eq!(store.read(on_002).unwrap(), b"two");
        assert_eq!(store.read(on_003).unwrap(), b"three");
        assert!(!store
            .exists(SecretId::new("beta", "storage_auth", None))
            .unwrap());
    }

    #[test]
    fn exists_finds_encrypted_and_plaintext_secrets() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);
        store.write(JWT, b"hunter2").unwrap();
        plaintext(&root, "prod/jwt.secret", b"hunter2");

        assert!(store.exists(JWT).unwrap());
        assert!(store.exists(SecretId::new("prod", "jwt", None)).unwrap());
        assert!(!store.exists(SecretId::new("beta", "other", None)).unwrap());
    }

    #[test]
    fn ids_that_arent_a_single_path_component_are_refused() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);

        for id in [
            SecretId::new("../prod", "jwt", None),
            SecretId::new("beta", "../../jwt", None),
            SecretId::new("beta", "", None),
            SecretId::new("beta", "jwt", Some("../antworker002")),
        ] {
            assert!(store.write(id, b"x").is_err(), "{id:?}");
            assert!(store.read(id).is_err(), "{id:?}");
        }
    }

    #[test]
    fn ensure_identity_makes_one_when_nothing_is_encrypted() {
        let root = TempDir::new().unwrap();
        plaintext(&root, "beta/jwt.secret", b"hunter2");
        let store = store_without_identity(&root);

        store.ensure_identity().unwrap();

        let path = store.write(JWT, b"hunter2").unwrap();
        assert!(path.exists());
        assert_eq!(store.read(JWT).unwrap(), b"hunter2");
    }

    #[test]
    fn ensure_identity_keeps_the_existing_one() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);
        store.write(JWT, b"hunter2").unwrap();

        store.ensure_identity().unwrap();

        assert_eq!(store.read(JWT).unwrap(), b"hunter2");
    }

    #[test]
    fn ensure_identity_refuses_when_secrets_are_encrypted_to_a_lost_one() {
        let root = TempDir::new().unwrap();
        store_with_identity(&root)
            .write(SecretId::new("beta", "key", Some("antworker002")), b"x")
            .unwrap();
        let store = store_without_identity(&root);

        let err = store.ensure_identity().unwrap_err().to_string();

        assert!(err.contains("key.secret.age"), "{err}");
    }

    /// A throwaway keychain file, so the test never touches the user's own keychains.
    struct ThrowawayKeychain {
        _dir: TempDir,
        path: PathBuf,
    }

    impl ThrowawayKeychain {
        fn new() -> Self {
            let dir = TempDir::new().unwrap();
            let path = dir.path().join("test.keychain-db");
            let status = Command::new(SECURITY)
                .args(["create-keychain", "-p", "test"])
                .arg(&path)
                .status()
                .unwrap();
            assert!(status.success());
            Self { _dir: dir, path }
        }
    }

    impl Drop for ThrowawayKeychain {
        fn drop(&mut self) {
            // Removes it from the search list too, which create-keychain added it to.
            let _ = Command::new(SECURITY)
                .arg("delete-keychain")
                .arg(&self.path)
                .status();
        }
    }

    #[test]
    fn keychain_reads_back_what_it_stored() {
        let keychain = ThrowawayKeychain::new();
        let store = Keychain::new("typesofants-test", "age", Some(keychain.path.clone()));
        let identity = Identity::generate();

        assert!(store.get().unwrap().is_none());
        store.put(&identity).unwrap();

        let read = store.get().unwrap().expect("stored");
        assert_eq!(
            read.to_string().expose_secret(),
            identity.to_string().expose_secret()
        );
    }

    #[test]
    fn keychain_refuses_to_replace_an_identity() {
        let keychain = ThrowawayKeychain::new();
        let store = Keychain::new("typesofants-test", "age", Some(keychain.path.clone()));
        let first = Identity::generate();
        store.put(&first).unwrap();

        assert!(store.put(&Identity::generate()).is_err());

        let read = store.get().unwrap().expect("stored");
        assert_eq!(
            read.to_string().expose_secret(),
            first.to_string().expose_secret()
        );
    }
}
