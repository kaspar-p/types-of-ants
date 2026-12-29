//! The person at the laptop's certificate in the macOS login keychain, where browsers find it for
//! ant-gateway's internal routes, which ask for one. Kept with its files: `ah` imports each newly
//! minted certificate and deletes the ones before it.

use std::path::{Path, PathBuf};

use ant_library::{identity, tls::Files};
use anyhow::Context;

/// The keychain browsers look in for a client certificate.
pub fn login_keychain() -> Result<PathBuf, anyhow::Error> {
    let home = std::env::var("HOME").context("HOME")?;
    Ok(PathBuf::from(home).join("Library/Keychains/login.keychain-db"))
}

/// Makes `keychain` hold the certificate in `files`, with its key, and none of `name`'s before
/// it. Whether it changed anything.
pub fn keep(files: &Files, name: &str, keychain: &Path) -> Result<bool, anyhow::Error> {
    let current = fingerprint(&files.dir().join(identity::CERTIFICATE_FILE))?;
    let held = fingerprints(name, keychain)?;
    if held == [current.clone()] {
        return Ok(false);
    }
    for old in held.iter().filter(|held| **held != current) {
        delete(old, keychain)?;
    }
    if !held.contains(&current) {
        import(files, name, keychain)?;
    }
    Ok(true)
}

/// The SHA-1 of the first certificate in a PEM file, as `security` prints it.
fn fingerprint(path: &Path) -> Result<String, anyhow::Error> {
    let pem = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let certificate = openssl::x509::X509::from_pem(&pem)?;
    let digest = certificate.digest(openssl::hash::MessageDigest::sha1())?;
    Ok(digest.iter().map(|byte| format!("{byte:02X}")).collect())
}

/// The SHA-1 of every certificate in `keychain` whose name is `name`.
fn fingerprints(name: &str, keychain: &Path) -> Result<Vec<String>, anyhow::Error> {
    let output = security(&[
        "find-certificate",
        "-a",
        "-Z",
        "-c",
        name,
        &keychain.to_string_lossy(),
    ]);
    // None found is a failure, with nothing printed.
    let Ok(output) = output else {
        return Ok(vec![]);
    };
    let mut found = vec![];
    let mut hash = None;
    for line in output.lines() {
        if let Some(sha1) = line.strip_prefix("SHA-1 hash: ") {
            hash = Some(sha1.trim().to_string());
        }
        // -c matches any part of a name; only the certificate named exactly is the person's.
        if line.trim() == format!("\"alis\"<blob>=\"{name}\"") {
            found.extend(hash.take());
        }
    }
    Ok(found)
}

/// Deletes a certificate, and its key when the keychain pairs them.
fn delete(sha1: &str, keychain: &Path) -> Result<(), anyhow::Error> {
    let keychain = keychain.to_string_lossy();
    if security(&["delete-identity", "-Z", sha1, &keychain]).is_err() {
        security(&["delete-certificate", "-Z", sha1, &keychain])?;
    }
    Ok(())
}

/// Imports the certificate, its chain and its key as one PKCS#12, the only form `security` takes
/// a PKCS#8 key in, letting Chrome and Safari use the key without asking each time.
fn import(files: &Files, name: &str, keychain: &Path) -> Result<(), anyhow::Error> {
    let read = |file: &str| {
        let path = files.dir().join(file);
        std::fs::read(&path).with_context(|| format!("reading {}", path.display()))
    };
    let key = openssl::pkey::PKey::private_key_from_pem(&read(identity::KEY_FILE)?)?;
    let mut certificates = openssl::x509::X509::stack_from_pem(&read(identity::CERTIFICATE_FILE)?)?;
    anyhow::ensure!(!certificates.is_empty(), "no certificate in {}", files.dir().display());
    let leaf = certificates.remove(0);
    let mut chain = openssl::stack::Stack::new()?;
    for certificate in certificates {
        chain.push(certificate)?;
    }
    // Only for the moment between writing and importing it, in a directory only its owner reads.
    let mut random = [0u8; 16];
    openssl::rand::rand_bytes(&mut random)?;
    let password: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let bundle = openssl::pkcs12::Pkcs12::builder()
        .name(name)
        .pkey(&key)
        .cert(&leaf)
        .ca(chain)
        .build2(&password)?
        .to_der()?;
    let dir = tempfile::TempDir::new()?;
    let path = dir.path().join("identity.p12");
    std::fs::write(&path, bundle)?;

    let path = path.to_string_lossy();
    let keychain = keychain.to_string_lossy();
    let mut args = vec!["import", &path, "-k", &keychain, "-f", "pkcs12", "-P", &password];
    for app in ["/Applications/Google Chrome.app", "/Applications/Safari.app"] {
        if Path::new(app).exists() {
            args.extend(["-T", app]);
        }
    }
    security(&args).map(|_| ())
}

fn security(args: &[&str]) -> Result<String, anyhow::Error> {
    let output = std::process::Command::new(crate::secrets::SECURITY)
        .args(args)
        .output()
        .context("running security")?;
    anyhow::ensure!(
        output.status.success(),
        "security {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(all(test, target_os = "macos"))]
mod test {
    use std::path::{Path, PathBuf};

    use ant_library::{identity, tls::Files};
    use openssl::{
        asn1::Asn1Time,
        ec::{EcGroup, EcKey},
        hash::MessageDigest,
        nid::Nid,
        pkey::PKey,
        x509::{X509NameBuilder, X509},
    };
    use tempfile::TempDir;

    use super::{fingerprint, fingerprints, keep, security};

    /// A keychain of the test's own, never the login keychain.
    struct Keychain {
        _dir: TempDir,
        path: PathBuf,
    }

    impl Keychain {
        fn new() -> Self {
            let dir = TempDir::new().unwrap();
            let path = dir.path().join("test.keychain-db");
            security(&["create-keychain", "-p", "test", &path.to_string_lossy()]).unwrap();
            Keychain { _dir: dir, path }
        }
    }

    impl Drop for Keychain {
        fn drop(&mut self) {
            let _ = security(&["delete-keychain", &self.path.to_string_lossy()]);
        }
    }

    /// A newly minted certificate for `name`, its key and roots, as `notary::Minted` writes them.
    fn mint(dir: &Path, name: &str) -> Files {
        let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
        let key = PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap();
        let mut subject = X509NameBuilder::new().unwrap();
        subject.append_entry_by_nid(Nid::COMMONNAME, name).unwrap();
        let subject = subject.build();
        let mut builder = X509::builder().unwrap();
        builder.set_version(2).unwrap();
        builder.set_subject_name(&subject).unwrap();
        builder.set_issuer_name(&subject).unwrap();
        builder.set_pubkey(&key).unwrap();
        builder
            .set_not_before(&Asn1Time::days_from_now(0).unwrap())
            .unwrap();
        builder
            .set_not_after(&Asn1Time::days_from_now(47).unwrap())
            .unwrap();
        builder.sign(&key, MessageDigest::sha256()).unwrap();
        let certificate = builder.build().to_pem().unwrap();
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(identity::CERTIFICATE_FILE), &certificate).unwrap();
        std::fs::write(dir.join(identity::ROOTS_FILE), &certificate).unwrap();
        std::fs::write(
            dir.join(identity::KEY_FILE),
            key.private_key_to_pem_pkcs8().unwrap(),
        )
        .unwrap();
        Files::new(dir.to_path_buf())
    }

    /// The identities, certificate and key together, a browser can offer from `keychain`.
    fn identities(keychain: &Path) -> String {
        security(&["find-identity", &keychain.to_string_lossy()]).unwrap()
    }

    #[test]
    fn keep_puts_the_certificate_with_its_key_in_the_keychain() {
        let keychain = Keychain::new();
        let dir = TempDir::new().unwrap();
        let files = mint(&dir.path().join("a"), "user.kasparpoland");

        assert!(keep(&files, "user.kasparpoland", &keychain.path).unwrap());

        let current = fingerprint(&files.dir().join(identity::CERTIFICATE_FILE)).unwrap();
        assert_eq!(
            fingerprints("user.kasparpoland", &keychain.path).unwrap(),
            [current.clone()]
        );
        assert!(
            identities(&keychain.path).contains(&current),
            "{}",
            identities(&keychain.path)
        );
    }

    #[test]
    fn keep_of_a_kept_certificate_changes_nothing() {
        let keychain = Keychain::new();
        let dir = TempDir::new().unwrap();
        let files = mint(&dir.path().join("a"), "user.kasparpoland");
        keep(&files, "user.kasparpoland", &keychain.path).unwrap();

        assert!(!keep(&files, "user.kasparpoland", &keychain.path).unwrap());
    }

    /// A browser offering the person two certificates could offer the expired one.
    #[test]
    fn keep_of_a_new_certificate_deletes_the_one_before() {
        let keychain = Keychain::new();
        let dir = TempDir::new().unwrap();
        let old = mint(&dir.path().join("old"), "user.kasparpoland");
        keep(&old, "user.kasparpoland", &keychain.path).unwrap();
        let new = mint(&dir.path().join("new"), "user.kasparpoland");

        assert!(keep(&new, "user.kasparpoland", &keychain.path).unwrap());

        let current = fingerprint(&new.dir().join(identity::CERTIFICATE_FILE)).unwrap();
        assert_eq!(
            fingerprints("user.kasparpoland", &keychain.path).unwrap(),
            [current.clone()]
        );
        let before = fingerprint(&old.dir().join(identity::CERTIFICATE_FILE)).unwrap();
        assert!(!identities(&keychain.path).contains(&before));
    }

    /// Another name containing the person's is someone else's.
    #[test]
    fn keep_leaves_other_names_alone() {
        let keychain = Keychain::new();
        let dir = TempDir::new().unwrap();
        let other = mint(&dir.path().join("other"), "user.kasparpoland2");
        keep(&other, "user.kasparpoland2", &keychain.path).unwrap();
        let files = mint(&dir.path().join("a"), "user.kasparpoland");

        keep(&files, "user.kasparpoland", &keychain.path).unwrap();

        assert_eq!(
            fingerprints("user.kasparpoland2", &keychain.path)
                .unwrap()
                .len(),
            1
        );
    }
}
