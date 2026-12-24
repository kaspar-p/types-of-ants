use std::path::PathBuf;

use anyhow::Context;
use serde::{Deserialize, Serialize};

/// Which `ah dev` runs are up on this laptop, one file per run in `dev-fs/processes/` at the
/// repository's root, named for its project and the arguments it was given, like
/// `ant-matchmaker.json` or `ant-matchmaker+client.json`. A file per run, and not one file for
/// all, so two `ah dev`s starting at once never write over each other.
pub struct DevProcesses {
    dir: PathBuf,
}

/// An `ah dev` run, as its file records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevProcess {
    pub pid: u32,
    /// Where its output goes, for a run `ah dev` started for another project; a run in a terminal
    /// prints there.
    pub log: Option<PathBuf>,
}

/// A run's claim on its file, removed when the run ends.
pub struct Claim {
    path: PathBuf,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl DevProcesses {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The name of the run of a project with its arguments.
    pub fn key(project: &str, args: &[String]) -> String {
        std::iter::once(project.to_string())
            .chain(args.iter().map(|arg| {
                arg.chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || "._-:".contains(c) {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect()
            }))
            .collect::<Vec<_>>()
            .join("+")
    }

    /// The run of `project` under `key`, if it's still up.
    pub fn running(&self, key: &str, project: &str) -> Option<DevProcess> {
        let process: DevProcess =
            serde_json::from_slice(&std::fs::read(self.path(key)).ok()?).ok()?;

        // Its pid is still a process, and still `ah dev` running this project: once a run ends,
        // its pid is free for any other process to be given.
        let ps = std::process::Command::new("ps")
            .args(["-p", &process.pid.to_string(), "-o", "command="])
            .output()
            .ok()?;
        String::from_utf8_lossy(&ps.stdout)
            .split_whitespace()
            .any(|word| word == project)
            .then_some(process)
    }

    /// Records `process` as the run under `key`, until the claim is dropped.
    pub fn claim(&self, key: &str, process: &DevProcess) -> Result<Claim, anyhow::Error> {
        std::fs::create_dir_all(&self.dir)
            .with_context(|| format!("failed to create {}", self.dir.display()))?;
        let path = self.path(key);
        std::fs::write(&path, serde_json::to_vec_pretty(process)?)
            .with_context(|| format!("failed to write {}", path.display()))?;
        Ok(Claim { path })
    }

    /// Where the output of a run `ah dev` starts for another project goes.
    pub fn log_path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.log"))
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Child, Command};

    use super::{DevProcess, DevProcesses};

    /// A process whose command line reads as `ah dev <project>` would, as `ps` shows it.
    fn fake_ah_dev(project: &str) -> Child {
        Command::new("bash")
            .args(["-c", &format!("exec -a 'ah dev {project}' sleep 30")])
            .spawn()
            .unwrap()
    }

    fn processes() -> (tempfile::TempDir, DevProcesses) {
        let dir = tempfile::tempdir().unwrap();
        let processes = DevProcesses::new(dir.path().join("processes"));
        (dir, processes)
    }

    fn wait_for_exec(child: &Child, project: &str) {
        for _ in 0..100 {
            let out = Command::new("ps")
                .args(["-p", &child.id().to_string(), "-o", "command="])
                .output()
                .unwrap();
            if String::from_utf8_lossy(&out.stdout).contains(project) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("the fake ah dev never ran");
    }

    #[test]
    fn key_is_the_project_alone_without_arguments() {
        assert_eq!(DevProcesses::key("ant-matchmaker", &[]), "ant-matchmaker");
    }

    #[test]
    fn key_carries_the_arguments() {
        assert_eq!(
            DevProcesses::key("ant-matchmaker", &["client".to_string()]),
            "ant-matchmaker+client"
        );
    }

    #[test]
    fn key_keeps_arguments_out_of_other_directories() {
        let key = DevProcesses::key("ant-archive-db", &["../x/--reset".to_string()]);

        assert!(!key.contains('/'), "{key}");
    }

    #[test]
    fn running_finds_a_claimed_run_that_is_up() {
        let (_dir, processes) = processes();
        let mut child = fake_ah_dev("ant-matchmaker");
        wait_for_exec(&child, "ant-matchmaker");
        let process = DevProcess {
            pid: child.id(),
            log: Some("/tmp/ant-matchmaker.log".into()),
        };

        let _claim = processes.claim("ant-matchmaker", &process).unwrap();

        assert_eq!(
            processes.running("ant-matchmaker", "ant-matchmaker"),
            Some(process)
        );
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn running_finds_nothing_once_the_run_ended() {
        let (_dir, processes) = processes();
        let mut child = fake_ah_dev("ant-matchmaker");
        wait_for_exec(&child, "ant-matchmaker");
        let process = DevProcess {
            pid: child.id(),
            log: None,
        };
        let _claim = processes.claim("ant-matchmaker", &process).unwrap();

        child.kill().unwrap();
        child.wait().unwrap();

        assert_eq!(processes.running("ant-matchmaker", "ant-matchmaker"), None);
    }

    /// A pid the run had once is another process's after it ends.
    #[test]
    fn running_finds_nothing_when_its_pid_is_another_process() {
        let (_dir, processes) = processes();
        let mut child = fake_ah_dev("ant-on-the-web");
        wait_for_exec(&child, "ant-on-the-web");
        let process = DevProcess {
            pid: child.id(),
            log: None,
        };
        let _claim = processes.claim("ant-matchmaker", &process).unwrap();

        assert_eq!(processes.running("ant-matchmaker", "ant-matchmaker"), None);
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn claim_is_gone_when_dropped() {
        let (_dir, processes) = processes();
        let mut child = fake_ah_dev("ant-matchmaker");
        wait_for_exec(&child, "ant-matchmaker");
        let process = DevProcess {
            pid: child.id(),
            log: None,
        };

        drop(processes.claim("ant-matchmaker", &process).unwrap());

        assert_eq!(processes.running("ant-matchmaker", "ant-matchmaker"), None);
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
