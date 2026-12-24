//! A service's secrets: files in its secret directory, TYPESOFANTS_SECRET_DIR (systemd's
//! credentials directory, %d, on a host; secrets/dev, or the directory `ah run` decrypts, on the
//! laptop). Each is read as the format its anthill.json declares:
//!
//! ```rs
//! let tek = load_secret("ant_archive_tek")?.parse::<format::Bytes32>()?;
//! ```

pub mod format;

use std::path::{Path, PathBuf};

use tracing::debug;

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("Failed to get secret: {0}")]
    Io(#[from] std::io::Error),

    #[error("Secret not found at any of: {candidates:?}")]
    SecretNotFound { candidates: Vec<PathBuf> },

    #[error("Secret {name} isn't {format:?}: {source:#}")]
    Format {
        name: String,
        format: anthill_manifest::AnthillSecretFormat,
        source: anyhow::Error,
    },
}

/// A secret's value as it was read, until its caller parses it as the format it holds.
pub struct Secret {
    name: String,
    bytes: Vec<u8>,
}

impl Secret {
    /// A secret read from somewhere other than a secret directory, like ant-zookeeper's
    /// secrets-db.
    pub fn new(name: &str, bytes: Vec<u8>) -> Self {
        Secret {
            name: name.to_string(),
            bytes,
        }
    }

    /// The value as `F`, the format the secret's anthill.json declares.
    pub fn parse<F: format::Format>(&self) -> Result<F, SecretError> {
        F::parse(&self.bytes).map_err(|source| SecretError::Format {
            name: self.name.clone(),
            format: F::FORMAT,
            source,
        })
    }
}

/// The file a secret is kept in: `{name}.secret`, in a secret directory, a unit's credentials
/// and secrets/dev.
pub fn file_name(name: &str) -> String {
    format!("{name}.secret")
}

/// The secret `name` in TYPESOFANTS_SECRET_DIR.
pub fn load_secret(name: &str) -> Result<Secret, SecretError> {
    let dir = PathBuf::from(
        dotenv::var("TYPESOFANTS_SECRET_DIR").expect("no TYPESOFANTS_SECRET_DIR defined"),
    );
    load_secret_in(&dir, name)
}

/// The secret `name` in `dir`, like `ah` reading secrets/dev. A file without `.secret`, as a
/// Compose file mounts one, is read when there's none with it.
pub fn load_secret_in(dir: &Path, name: &str) -> Result<Secret, SecretError> {
    let candidates = vec![dir.join(file_name(name)), dir.join(name)];
    for path in &candidates {
        if std::fs::exists(path)? {
            return Ok(Secret::new(name, read(path)?));
        }
    }
    Err(SecretError::SecretNotFound { candidates })
}

/// A secret at `path`, like one a Compose file mounts and names by a variable such as the
/// Postgres image's POSTGRES_PASSWORD_FILE. Its name is the file's.
pub fn load_secret_file(path: &Path) -> Result<Secret, SecretError> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    Ok(Secret::new(&name, read(path)?))
}

fn read(path: &Path) -> Result<Vec<u8>, SecretError> {
    debug!("Reading secret: {}", path.display());
    Ok(std::fs::read(path)?)
}
