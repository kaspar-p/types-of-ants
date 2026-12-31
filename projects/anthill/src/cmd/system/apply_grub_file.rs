//! Installs the grub files in `images/grub.d/` on hosts: settings grub's configuration reads, like
//! the kernel's command line, which a host takes at its next boot.

use anyhow::Context;
use clap_complete::engine::ArgValueCandidates;

use super::{images::GRUB_FILES, remote};
use crate::{
    complete::{complete_grub_files, complete_hosts},
    git::GitState,
};

/// Installs one of images/grub.d/' files in hosts' /etc/default/grub.d/ and runs update-grub, so
/// each host boots with it from its next boot. Prints the kernel command line the host will boot
/// with. Applies it to every host at once, and asks once for the ant user's sudo password, the
/// same on every host.
#[derive(clap::Args)]
pub struct ApplyGrubFileCmd {
    /// The file, a `.cfg` in images/grub.d/, with or without `.cfg`, like `90-typesofants-psi`.
    #[arg(add = ArgValueCandidates::new(complete_grub_files))]
    file: String,

    /// The hosts to apply it to, each as 008, antworker008 or antworker008.hosts.typesofants.org.
    /// Without any, every host ant-host-agent deploys to.
    #[arg(add = ArgValueCandidates::new(complete_hosts))]
    hosts: Vec<String>,
}

/// Run on each host as root.
const APPLY_GRUB_FILE_SH: &str = include_str!("apply-grub-file.sh");

pub async fn apply_grub_file(cmd: ApplyGrubFileCmd) -> Result<(), anyhow::Error> {
    let root = GitState::new().context("failed to find git root")?.root;
    let file = GRUB_FILES.file(&root.join(GRUB_FILES.dir), &cmd.file)?;
    let hosts = remote::hosts(&root, &cmd.hosts)?;
    remote::apply(&hosts, &file.name, APPLY_GRUB_FILE_SH, &file.script_args()).await
}

#[cfg(test)]
mod test {
    use std::{
        process::Command,
        sync::atomic::{AtomicUsize, Ordering},
    };

    use super::{
        super::images::{HostFile, GRUB_FILES},
        APPLY_GRUB_FILE_SH,
    };

    #[test]
    fn grub_files_are_images_grub_d_cfgs_in_order() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "90-typesofants-psi.cfg",
            "50-typesofants-a.cfg",
            "README.md",
        ] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }

        assert_eq!(
            GRUB_FILES.names(dir.path()).unwrap(),
            vec!["50-typesofants-a.cfg", "90-typesofants-psi.cfg"]
        );
    }

    #[test]
    fn grub_file_refuses_what_isnt_one_naming_the_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("90-typesofants-psi.cfg"), "").unwrap();

        for asked in ["90-nothing", "../90-typesofants-psi", "/etc/default/grub"] {
            let error = format!("{:#}", GRUB_FILES.file(dir.path(), asked).unwrap_err());
            assert!(
                error.ends_with("the grub files are 90-typesofants-psi.cfg"),
                "{asked}: {error}"
            );
        }
    }

    /// The images/grub.d/ file this repository has, as `ah system apply-grub-file` reads it.
    fn psi() -> HostFile {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../images/grub.d");
        GRUB_FILES
            .file(std::path::Path::new(dir), "90-typesofants-psi")
            .unwrap()
    }

    /// The hosts' Ubuntu release with its grub, see tests/grub-host.
    struct Host {
        name: String,
    }

    impl Host {
        fn start() -> Host {
            let context = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/grub-host");
            let built = Command::new("docker")
                .args(["build", "-q", "-t", "anthill-grub-host", context])
                .output()
                .unwrap();
            assert!(built.status.success(), "{built:?}");
            // Tests run at once in one process: each host is its own container.
            static HOSTS: AtomicUsize = AtomicUsize::new(0);
            let name = format!(
                "anthill-grub-host-{}-{}",
                std::process::id(),
                HOSTS.fetch_add(1, Ordering::Relaxed)
            );
            let run = Command::new("docker")
                .args(["run", "-d", "--rm", "--name", &name, "anthill-grub-host"])
                .output()
                .unwrap();
            assert!(run.status.success(), "{run:?}");
            Host { name }
        }

        /// Runs a command as root, its stdout.
        fn sh(&self, command: &str) -> String {
            let output = Command::new("docker")
                .args(["exec", &self.name, "bash", "-c", command])
                .output()
                .unwrap();
            String::from_utf8_lossy(&output.stdout).into_owned()
        }

        /// Runs apply-grub-file.sh as root, as `ah system apply-grub-file` does, for `file`.
        fn apply(&self, file: &HostFile) -> std::process::Output {
            let [name, content] = file.script_args();
            Command::new("docker")
                .args([
                    "exec",
                    &self.name,
                    "bash",
                    "-c",
                    APPLY_GRUB_FILE_SH,
                    "ant-host",
                ])
                .args([name, content])
                .output()
                .unwrap()
        }
    }

    impl Drop for Host {
        fn drop(&mut self) {
            let _ = Command::new("docker")
                .args(["rm", "-f", &self.name])
                .output();
        }
    }

    #[test]
    fn apply_grub_file_sh_installs_it_and_the_host_boots_with_it() {
        let host = Host::start();
        let file = psi();

        let output = host.apply(&file);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "cmdline\troot=/dev/vda1 ro psi=1\n"
        );
        assert_eq!(
            host.sh("stat -c %a /etc/default/grub.d/90-typesofants-psi.cfg"),
            "644\n"
        );
        assert_eq!(
            host.sh("cat /etc/default/grub.d/90-typesofants-psi.cfg"),
            file.content
        );

        // Again, as a changed file would be: the host still boots with it once.
        let again = host.apply(&file);
        assert!(again.status.success(), "{again:?}");
        assert_eq!(again.stdout, output.stdout);
    }

    #[test]
    fn apply_grub_file_sh_leaves_the_host_as_it_was_when_update_grub_fails() {
        let host = Host::start();
        let broken = HostFile {
            name: "90-typesofants-broken.cfg".to_string(),
            content: "GRUB_CMDLINE_LINUX=\"$GRUB_CMDLINE_LINUX psi=1\n".to_string(),
        };
        let files = host.sh("ls -l --time-style=full-iso /etc/default/grub.d");
        let before = host.sh("cat /boot/grub/grub.cfg");

        let output = host.apply(&broken);
        assert!(!output.status.success(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("90-typesofants-broken.cfg"), "{stderr}");
        assert_eq!(
            host.sh("ls -l --time-style=full-iso /etc/default/grub.d"),
            files
        );
        assert_eq!(host.sh("cat /boot/grub/grub.cfg"), before);
    }
}
