use std::path::PathBuf;

use ant_library::services::Services;
use clap_complete::engine::CompletionCandidate;

use crate::cmd::system::images::{Kind, BOOT_UNITS, GRUB_FILES};

/// The repository's root, from the shell's directory, which a completer can't fail from: without
/// one there's nothing to offer.
fn root() -> Option<PathBuf> {
    git2::Repository::discover(".")
        .ok()?
        .workdir()
        .map(PathBuf::from)
}

pub fn complete_projects(_current: &std::ffi::OsStr) -> Vec<CompletionCandidate> {
    let Some(root) = root() else {
        return vec![];
    };
    let Ok(entries) = std::fs::read_dir(root.join("projects")) else {
        return vec![];
    };

    entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| e.file_name().into_string().ok())
        .map(CompletionCandidate::new)
        .collect()
}

/// images/' files of `kind`, without their extension, which they're named by as well.
fn complete_host_files(kind: &Kind) -> Vec<CompletionCandidate> {
    let Some(root) = root() else {
        return vec![];
    };
    kind.names(&root.join(kind.dir))
        .unwrap_or_default()
        .iter()
        .map(|name| CompletionCandidate::new(name.trim_end_matches(kind.extension)))
        .collect()
}

pub fn complete_boot_units() -> Vec<CompletionCandidate> {
    complete_host_files(&BOOT_UNITS)
}

pub fn complete_grub_files() -> Vec<CompletionCandidate> {
    complete_host_files(&GRUB_FILES)
}

/// Every host that takes deployments, by its ID.
pub fn complete_hosts() -> Vec<CompletionCandidate> {
    let Some(services) =
        root().and_then(|root| Services::from_path(&root.join("services.json")).ok())
    else {
        return vec![];
    };
    services
        .hosts()
        .map(|(id, _)| CompletionCandidate::new(id))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use ant_library::services::Services;
    use clap::CommandFactory;

    /// What the shell is offered for the last of `line`'s words, from the repository.
    fn completions(line: &[&str]) -> Vec<String> {
        let args: Vec<OsString> = line.iter().map(OsString::from).collect();
        let index = args.len() - 1;
        clap_complete::engine::complete(&mut crate::Cli::command(), args, index, None)
            .unwrap()
            .iter()
            .map(|candidate| candidate.get_value().to_string_lossy().into_owned())
            .collect()
    }

    fn hosts_starting(prefix: &str) -> Vec<String> {
        let root = git2::Repository::discover(".").unwrap();
        let services = Services::from_path(&root.workdir().unwrap().join("services.json")).unwrap();
        services
            .hosts()
            .map(|(id, _)| id.to_string())
            .filter(|host| host.starts_with(prefix))
            .collect()
    }

    #[test]
    fn system_apply_boot_unit_completes_images_boot_units() {
        assert_eq!(
            completions(&["ah", "system", "apply-boot-unit", "typesofants-"]),
            vec!["typesofants-cpu-performance", "typesofants-zswap-zsmalloc"]
        );
    }

    #[test]
    fn system_apply_grub_file_completes_images_grub_files() {
        assert_eq!(
            completions(&["ah", "system", "apply-grub-file", "90-"]),
            vec!["90-typesofants-psi"]
        );
    }

    #[test]
    fn system_apply_boot_unit_completes_hosts() {
        let hosts = hosts_starting("antworker");
        assert!(!hosts.is_empty());

        assert_eq!(
            completions(&[
                "ah",
                "system",
                "apply-boot-unit",
                "typesofants-cpu-performance",
                "antworker006",
                "antworker",
            ]),
            hosts
        );
    }

    #[test]
    fn system_probe_completes_hosts() {
        assert_eq!(
            completions(&["ah", "system", "probe", "antworker"]),
            hosts_starting("antworker")
        );
    }

    #[test]
    fn curl_completes_host() {
        assert_eq!(
            completions(&["ah", "curl", "ant-host-agent:infra/", "--host", "antworker"]),
            hosts_starting("antworker")
        );
    }
}
