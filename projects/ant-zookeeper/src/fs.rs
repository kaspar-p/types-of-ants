use std::path::{Path, PathBuf};

use ant_library::host_architecture::HostArchitecture;

pub(crate) fn artifact_persist_dir(root_dir: &PathBuf) -> PathBuf {
    root_dir.join("artifacts-db")
}

pub(crate) fn artifact_file_name(
    project: &str,
    arch: Option<&HostArchitecture>,
    version: &str,
) -> String {
    format!(
        "{}.{}.{}.bld",
        project,
        arch.map(|a| a.as_str()).unwrap_or("noarch"),
        version
    )
}

pub fn envs_persist_dir(root_dir: &PathBuf) -> PathBuf {
    root_dir.join("envs")
}

pub(crate) fn project_envs_file_name(project: &str, environment: &str) -> String {
    format!("{project}.{environment}.build.cfg")
}

pub fn global_envs_file_name(environment: &str) -> String {
    format!("{environment}.build.cfg")
}

pub(crate) fn services_persist_dir(root_dir: &PathBuf) -> PathBuf {
    root_dir.join("services-db")
}

/// Scratch space for unpacking and repacking artifacts, on the same filesystem as `artifacts-db`
/// and `services-db` so a finished tarball is moved out, not copied. Nothing in it outlives the
/// request or step that made it.
pub(crate) fn scratch_dir(root_dir: &Path) -> PathBuf {
    root_dir.join("tmp")
}

/// Empty the scratch directory, making it if there's none. Only for startup, while nothing of this
/// process is using it: a run killed mid-step leaves its scratch behind, which no one else removes.
pub fn clear_scratch(root_dir: &Path) -> Result<(), std::io::Error> {
    let scratch = scratch_dir(root_dir);
    match std::fs::remove_dir_all(&scratch) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    std::fs::create_dir_all(&scratch)
}

pub(crate) fn services_file_name(
    project: &str,
    arch: Option<&HostArchitecture>,
    version: &str,
) -> String {
    format!("{}.deployable", artifact_file_name(project, arch, version))
}

#[cfg(test)]
mod test {
    use tempfile::TempDir;

    use super::{clear_scratch, scratch_dir};

    /// What a run killed mid-replication left behind is gone, and the directory is there for the
    /// next replication's own scratch.
    #[test]
    fn clear_scratch_removes_what_an_interrupted_run_left() {
        let root = TempDir::new().unwrap();
        let root_dir = root.path().to_path_buf();
        let left = scratch_dir(&root_dir).join(".tmpAbCdEf/unpack");
        std::fs::create_dir_all(&left).unwrap();
        std::fs::write(left.join("anthill.json"), "{}").unwrap();

        clear_scratch(&root_dir).unwrap();

        let entries: Vec<_> = std::fs::read_dir(scratch_dir(&root_dir)).unwrap().collect();
        assert!(entries.is_empty(), "{entries:?}");
    }

    #[test]
    fn clear_scratch_makes_the_directory_on_first_start() {
        let root = TempDir::new().unwrap();
        let root_dir = root.path().to_path_buf();

        clear_scratch(&root_dir).unwrap();

        assert!(scratch_dir(&root_dir).is_dir());
    }
}
