//! The files in `images/` that `ah system` installs on hosts, as the command line names them.

use std::path::Path;

use anyhow::Context;
use base64ct::{Base64, Encoding};

/// A file from images/: its name, like `typesofants-cpu-performance.service`, and its content.
#[derive(Debug, PartialEq)]
pub(crate) struct HostFile {
    pub name: String,
    pub content: String,
}

/// One kind of file images/ holds for hosts, each kind in its own directory and named its own way.
pub(crate) struct Kind {
    /// What one is called, like "boot unit".
    pub called: &'static str,
    /// Where they are, from the repository's root.
    pub dir: &'static str,
    pub prefix: &'static str,
    pub extension: &'static str,
}

/// systemd units that set again what the kernel forgets at every boot.
pub(crate) const BOOT_UNITS: Kind = Kind {
    called: "boot unit",
    dir: "images",
    prefix: "typesofants-",
    extension: ".service",
};

/// Settings for grub's configuration, read by update-grub from /etc/default/grub.d/, like the
/// kernel's command line.
pub(crate) const GRUB_FILES: Kind = Kind {
    called: "grub file",
    dir: "images/grub.d",
    prefix: "",
    extension: ".cfg",
};

impl HostFile {
    /// The script's arguments that install it: its name and its content, base64, neither with
    /// spaces.
    pub(crate) fn script_args(&self) -> [String; 2] {
        [
            self.name.clone(),
            Base64::encode_string(self.content.as_bytes()),
        ]
    }
}

impl Kind {
    /// Every file of this kind in `dir`, by name, in order.
    pub(crate) fn names(&self, dir: &Path) -> Result<Vec<String>, anyhow::Error> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.starts_with(self.prefix) && name.ends_with(self.extension))
            .collect();
        names.sort();
        Ok(names)
    }

    /// The file `asked` names in `dir`, with or without its extension. Anything else, a path
    /// included, is refused, naming the files there are.
    pub(crate) fn file(&self, dir: &Path, asked: &str) -> Result<HostFile, anyhow::Error> {
        let name = match asked.ends_with(self.extension) {
            true => asked.to_string(),
            false => format!("{asked}{}", self.extension),
        };
        let names = self.names(dir)?;
        anyhow::ensure!(
            names.contains(&name),
            "no {} {name} in {}, the {}s are {}",
            self.called,
            dir.display(),
            self.called,
            names.join(", ")
        );
        let content = std::fs::read_to_string(dir.join(&name))
            .with_context(|| format!("reading {}", dir.join(&name).display()))?;
        Ok(HostFile { name, content })
    }
}
