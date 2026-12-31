//! secrets-db, the laptop's store of every environment's secrets. Each is encrypted with age, as
//! `{name}.secret.age`, to the identity in the macOS Keychain, and decrypted in memory only when
//! it's used.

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
use ant_library::secret::{file_name, Secret};
use anyhow::Context;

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
pub(crate) const SECURITY: &str = "/usr/bin/security";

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
        let identity = identity.trim().parse::<Identity>().map_err(|e| {
            anyhow::anyhow!("the Keychain's {} isn't an age identity: {e}", self.service)
        })?;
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
        check_component("name", id.name)?;
        self.environment_dir(id.environment, id.host)
    }

    /// The directory holding `environment`'s secrets, or `host`'s own there, checked the same.
    fn environment_dir(
        &self,
        environment: &str,
        host: Option<&str>,
    ) -> Result<PathBuf, anyhow::Error> {
        check_component("environment", environment)?;
        let dir = self.secrets_dir().join(environment);
        Ok(match host {
            Some(host) => {
                check_component("host", host)?;
                dir.join("hosts").join(host)
            }
            None => dir,
        })
    }

    /// The names of `environment`'s secrets, or of `host`'s own there, sorted.
    pub fn list(
        &self,
        environment: &str,
        host: Option<&str>,
    ) -> Result<Vec<String>, anyhow::Error> {
        let dir = self.environment_dir(environment, host)?;
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e).with_context(|| format!("list {}", dir.display())),
        };
        let mut names = vec![];
        for entry in entries {
            let file_name = entry?.file_name();
            if let Some(name) = file_name
                .to_str()
                .and_then(|f| f.strip_suffix(ENCRYPTED_SUFFIX))
            {
                names.push(name.to_string());
            }
        }
        names.sort();
        Ok(names)
    }

    /// The secret's file.
    pub fn encrypted_path(&self, id: SecretId) -> Result<PathBuf, anyhow::Error> {
        Ok(self.dir(id)?.join(encrypted_file_name(id.name)))
    }

    /// The identity every secret is encrypted to, which decrypts them all.
    pub fn identity(&self) -> Result<Identity, anyhow::Error> {
        self.identities.get()?.context(
            "no age identity for secrets-db in the Keychain: secrets are encrypted to the \
             identity on the machine that encrypted them",
        )
    }

    /// The secret's value, decrypted.
    pub fn read(&self, id: SecretId) -> Result<Vec<u8>, anyhow::Error> {
        let path = self.encrypted_path(id)?;
        let ciphertext = match std::fs::read(&path) {
            Ok(ciphertext) => ciphertext,
            Err(e) if e.kind() == ErrorKind::NotFound => anyhow::bail!(
                "no secret at {}: `ah tool secret create` encrypts one",
                path.display()
            ),
            Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
        };
        self.decrypt(&ciphertext, &path)
    }

    /// A secret to parse as the format its caller reads it as, where [`Self::read`] gives its
    /// bytes to pass on unread.
    pub fn load(&self, id: SecretId) -> Result<Secret, anyhow::Error> {
        Ok(Secret::new(id.name, self.read(id)?))
    }

    /// The identity's public key: what secrets are encrypted to, and what ant-backing-it-up
    /// encrypts ant-archive-db's backups to, so only this machine reads them.
    pub fn recipient(&self) -> Result<age::pq::Recipient, anyhow::Error> {
        Ok(self.identity()?.to_public())
    }

    /// `value` encrypted to the identity, armored.
    pub fn encrypt(&self, value: &[u8], path: &Path) -> Result<String, anyhow::Error> {
        let identity = self.identity()?;
        age::encrypt_and_armor(&identity.to_public(), value)
            .with_context(|| format!("encrypt {}", path.display()))
    }

    /// `ciphertext`, read from `path`, decrypted with the identity.
    pub fn decrypt(&self, ciphertext: &[u8], path: &Path) -> Result<Vec<u8>, anyhow::Error> {
        let identity = self.identity()?;
        age::decrypt(&identity, ciphertext).with_context(|| format!("decrypt {}", path.display()))
    }

    /// Whether the secret exists.
    pub fn exists(&self, id: SecretId) -> Result<bool, anyhow::Error> {
        Ok(self.encrypted_path(id)?.exists())
    }

    /// Write the secret encrypted, replacing it. Returns where it's written.
    pub fn write(&self, id: SecretId, value: &[u8]) -> Result<PathBuf, anyhow::Error> {
        let path = self.encrypted_path(id)?;
        let ciphertext = self.encrypt(value, &path)?;
        write_private(&path, ciphertext.as_bytes())?;
        Ok(path)
    }

    /// `environment`'s secrets `names`, decrypted as `{name}.secret` files in a directory only this
    /// user can read, for a process that reads them with `load_secret` on this machine. The
    /// directory and its files are removed when it's dropped.
    pub fn decrypted_dir(
        &self,
        environment: &str,
        names: &[&str],
    ) -> Result<tempfile::TempDir, anyhow::Error> {
        let dir = tempfile::Builder::new()
            .prefix("typesofants-secrets-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()?;
        for name in names {
            let value = self.read(SecretId::new(environment, name, None))?;
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(dir.path().join(file_name(name)))?;
            file.write_all(&value)?;
        }
        Ok(dir)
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

/// Write `content` to `path`, replacing it, readable only by this user. A reader never sees it
/// half-written.
pub fn write_private(path: &Path, content: &[u8]) -> Result<(), anyhow::Error> {
    let dir = path.parent().context("a file is in a directory")?;
    let name = path.file_name().context("a file has a name")?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.tmp", name.to_string_lossy()));
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .with_context(|| format!("open {}", tmp.display()))?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        file.write_all(content)?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// How an encrypted secret's file name ends, after its name.
const ENCRYPTED_SUFFIX: &str = ".secret.age";

fn encrypted_file_name(name: &str) -> String {
    format!("{}.age", file_name(name))
}

/// A part of a secret's path, checked to be one path component, so an id can't point anywhere
/// else in the filesystem.
fn check_component(field: &str, value: &str) -> Result<(), anyhow::Error> {
    anyhow::ensure!(
        is_path_component(value),
        "invalid secret {field} [{value}], must only contain [A-Za-z0-9._-] and not '..'"
    );
    Ok(())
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
        } else if path.to_string_lossy().ends_with(ENCRYPTED_SUFFIX) {
            found.push(path);
        }
    }
    Ok(found)
}

/// An identity store in memory, for tests.
pub mod memory {
    use std::{path::Path, sync::Arc, sync::Mutex};

    use age::pq::Identity;

    use super::{IdentityStore, SecretStore};

    #[derive(Default)]
    pub struct MemoryIdentities(Mutex<Option<Identity>>);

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
    pub fn store_with_identity(root: &Path) -> SecretStore {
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

    #[test]
    fn list_names_an_environments_secrets() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);
        store
            .write(SecretId::new("beta", "twilio", None), b"a")
            .unwrap();
        store.write(JWT, b"b").unwrap();
        store
            .write(SecretId::new("beta", "tls_key", Some("antworker002")), b"c")
            .unwrap();
        store
            .write(SecretId::new("prod", "mailjet", None), b"d")
            .unwrap();

        assert_eq!(store.list("beta", None).unwrap(), vec!["jwt", "twilio"]);
        assert_eq!(
            store.list("beta", Some("antworker002")).unwrap(),
            vec!["tls_key"]
        );
    }

    #[test]
    fn list_names_none_in_an_environment_without_secrets() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);

        assert!(store.list("beta", None).unwrap().is_empty());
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

        assert_eq!(path, root.path().join("secrets-db/beta/jwt.secret.age"));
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
    fn write_replaces_the_secret() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);
        store.write(JWT, b"old").unwrap();

        store.write(JWT, b"new").unwrap();

        assert_eq!(store.read(JWT).unwrap(), b"new");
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

        let err = format!("{:#}", store_with_identity(&root).read(JWT).unwrap_err());

        assert!(err.contains("beta/jwt.secret"), "{err}");
    }

    #[test]
    fn host_specific_secrets_are_the_hosts_own() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);
        let on_002 = SecretId::new("beta", "storage_auth", Some("antworker002"));
        let on_003 = SecretId::new("beta", "storage_auth", Some("antworker003"));

        let path = store.write(on_002, b"two").unwrap();
        store.write(on_003, b"three").unwrap();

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

    /// The files a process that reads `load_secret` is given, gone with the directory.
    #[test]
    fn decrypted_dir_holds_each_secret_only_while_it_lives() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);
        store.write(JWT, b"hunter2").unwrap();
        store
            .write(SecretId::new("beta", "db_password", None), b"\x00\xff")
            .unwrap();

        let dir = store
            .decrypted_dir("beta", &["jwt", "db_password"])
            .unwrap();
        let path = dir.path().to_path_buf();

        assert_eq!(std::fs::read(path.join("jwt.secret")).unwrap(), b"hunter2");
        assert_eq!(
            std::fs::read(path.join("db_password.secret")).unwrap(),
            b"\x00\xff"
        );
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o700);
        assert_eq!(mode(&path.join("jwt.secret")), 0o600);
        drop(dir);
        assert!(!path.exists());
    }

    #[test]
    fn decrypted_dir_refuses_a_missing_secret() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);

        let err = format!("{:#}", store.decrypted_dir("beta", &["jwt"]).unwrap_err());

        assert!(err.contains("jwt.secret.age"), "{err}");
    }

    #[test]
    fn exists_finds_written_secrets() {
        let root = TempDir::new().unwrap();
        let store = store_with_identity(&root);
        store.write(JWT, b"hunter2").unwrap();

        assert!(store.exists(JWT).unwrap());
        assert!(!store.exists(SecretId::new("prod", "jwt", None)).unwrap());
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

        let err = format!("{:#}", store.ensure_identity().unwrap_err());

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
