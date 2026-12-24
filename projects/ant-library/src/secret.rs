use std::path::{Path, PathBuf};

use tracing::debug;

/// Load a secret from the secret directory wherever it's configured. It must be the case that
/// the TYPESOFANTS_SECRET_DIR is defined in the systemd unit file ass %d, see:
/// https://systemd.io/CREDENTIALS
///
/// Where the name of the file matches the name of the secret with the ".secret" suffix.
/// The file holds the secret's value itself: systemd's credential on a host, a file of
/// secrets/dev or one `ah run` decrypts, on the laptop.
///
/// ```rs
/// let db_name: String = load_secret("my_db_name")
/// ```
/// will read the file $TYPESOFANTS_SECRET_DIR/my_db_name.secret
pub fn load_secret(secret_name: &str) -> Result<String, anyhow::Error> {
    Ok(String::from_utf8(load_secret_binary(secret_name)?)?
        .trim()
        .to_owned())
}

/// [`load_secret`] from `secret_dir` in place of TYPESOFANTS_SECRET_DIR, like `ah` reading
/// secrets/dev.
pub fn load_secret_in(secret_dir: &Path, secret_name: &str) -> Result<String, anyhow::Error> {
    Ok(String::from_utf8(read_secret(find_secret(
        secret_name,
        Some(secret_dir.to_path_buf()),
    ))?)?
    .trim()
    .to_owned())
}

/// Canonicalize the name of a secret
pub fn secret_name(name: &str) -> String {
    if name.ends_with(".secret") {
        name.to_string()
    } else {
        name.to_string() + ".secret"
    }
}

fn secret_name_no_extension(name: &str) -> String {
    let mut parts = name.split(".secret");
    let name = parts.next().expect("invalid string");
    assert!(!name.contains(".secret"));

    name.to_string()
}

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("Failed to get secret: {0}")]
    Io(#[from] std::io::Error),

    #[error("Secret not found at any of: {candidates:?}")]
    SecretNotFound { candidates: Vec<PathBuf> },
}

/// Return the filepath to a secret, useful if you don't want to read the secret content but you still
/// need to refer to the secret. For example, ant-host-agent needs this to replicate secrets down to
/// the deployed services.
fn find_secret(secret: &str, secret_dir: Option<PathBuf>) -> Vec<PathBuf> {
    let secret_dir = secret_dir.unwrap_or_else(|| {
        std::path::PathBuf::from(
            dotenv::var("TYPESOFANTS_SECRET_DIR").expect("no TYPESOFANTS_SECRET_DIR defined"),
        )
    });

    let paths = vec![
        secret_dir.join(secret_name(secret)),
        secret_dir.join(secret_name_no_extension(secret)),
    ];

    paths
}

/// Load a secret from the secret directory wherever it's configured. It must be the case that
/// the TYPESOFANTS_SECRET_DIR is defined in the systemd unit file ass %d, see:
/// https://systemd.io/CREDENTIALS
///
/// Where the name of the file matches the name of the secret with the ".secret" suffix.
/// The file holds the secret's value itself: systemd's credential on a host, a file of
/// secrets/dev or one `ah run` decrypts, on the laptop.
///
/// ```rs
/// let secret_key: Vec<u8> = load_secret("my-secret_key")
/// ```
/// will read the file $TYPESOFANTS_SECRET_DIR/secret_key.secret
pub fn load_secret_binary(secret: &str) -> Result<Vec<u8>, SecretError> {
    read_secret(find_secret(secret, None))
}

/// The first of `paths` that exists, read.
fn read_secret(paths: Vec<PathBuf>) -> Result<Vec<u8>, SecretError> {
    for path in &paths {
        if !std::fs::exists(path)? {
            continue;
        }

        debug!("Reading secret: {}", path.display());
        let secret_content = std::fs::read(path)?;

        return Ok(secret_content);
    }

    Err(SecretError::SecretNotFound { candidates: paths })
}
