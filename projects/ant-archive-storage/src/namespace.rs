//! A node's blobs are in namespaces: `main`, ant-archive's, and system ones like `.sys-bootstrap`,
//! which ant-backing-it-up keeps ant-archive-db's backups in. A user reaches only the namespaces
//! its line in `ant_archive_storage_auth` grants.
//!
//! No namespace's directory is inside another's, so walking one never reaches another's blobs:
//! `main`'s is `{root}/blobs`, a system namespace's `{root}/{name}/blobs`.

use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

use crate::err::AntArchiveStorageError;

/// What every system namespace's name starts with. `main` refuses keys that do, so a system
/// namespace's path without its slash never reads as a key.
pub const SYSTEM_PREFIX: &str = ".sys-";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Namespace {
    Main,
    /// `.sys-` then lowercase letters and dashes: a name, never a path.
    System(String),
}

impl Namespace {
    /// The system namespace `name`, if it is one.
    pub fn system(name: &str) -> Option<Self> {
        let rest = name.strip_prefix(SYSTEM_PREFIX)?;
        let valid = !rest.is_empty() && rest.bytes().all(|b| matches!(b, b'a'..=b'z' | b'-'));
        valid.then(|| Namespace::System(name.to_string()))
    }

    /// As the auth secret grants it.
    pub fn name(&self) -> &str {
        match self {
            Namespace::Main => ant_library::secret::format::MAIN,
            Namespace::System(name) => name,
        }
    }

    /// Where the namespace's blobs are, under the node's `root`.
    pub fn blobs_dir(&self, root: &Path) -> PathBuf {
        match self {
            Namespace::Main => root.join("blobs"),
            Namespace::System(name) => root.join(name).join("blobs"),
        }
    }

    /// `main`, and every system namespace with a directory under `root`.
    pub async fn on_disk(root: &Path) -> Result<Vec<Namespace>, AntArchiveStorageError> {
        let mut namespaces = vec![Namespace::Main];
        let mut entries = match tokio::fs::read_dir(root).await {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(namespaces),
            Err(e) => {
                return Err(AntArchiveStorageError::InternalServerError(
                    "ANT-ERR-203",
                    Some(e.into()),
                ))
            }
        };
        while let Some(entry) = entries.next_entry().await.map_err(|e| {
            AntArchiveStorageError::InternalServerError("ANT-ERR-204", Some(e.into()))
        })? {
            if let Some(namespace) = entry.file_name().to_str().and_then(Namespace::system) {
                namespaces.push(namespace);
            }
        }
        Ok(namespaces)
    }
}

#[cfg(test)]
mod test {
    use super::Namespace;

    #[test]
    fn system_namespaces_are_names() {
        assert_eq!(
            Namespace::system(".sys-bootstrap"),
            Some(Namespace::System(".sys-bootstrap".to_string()))
        );
        for name in [
            "main",
            ".sys-",
            ".sys-UPPER",
            ".sys-a.b",
            ".sys-a/b",
            ".sys-../x",
            "../.sys-x",
            "sys-x",
        ] {
            assert_eq!(Namespace::system(name), None, "{name}");
        }
    }
}
