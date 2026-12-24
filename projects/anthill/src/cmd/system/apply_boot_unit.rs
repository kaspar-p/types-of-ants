//! Installs the boot units in `images/`, `typesofants-*.service`, on hosts: a setting the kernel
//! forgets at every boot, like the CPU governor or zswap's pool, set again by systemd.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use ant_library::services::host_address;
use anyhow::Context;
use base64ct::{Base64, Encoding};
use clap_complete::engine::ArgValueCandidates;

use super::remote;
use crate::{
    complete::{complete_boot_units, complete_hosts},
    git::GitState,
};

/// Installs one of images/' boot units on hosts, enables it so it runs at every boot, and starts
/// it, or runs it again when it's already there, as the file in images/ now says. Applies it to
/// every host at once, and asks once for the ant user's sudo password, the same on every host.
#[derive(clap::Args)]
pub struct ApplyBootUnitCmd {
    /// The unit, a `typesofants-*.service` in images/, with or without `.service`, like
    /// `typesofants-cpu-performance`.
    #[arg(add = ArgValueCandidates::new(complete_boot_units))]
    unit: String,

    /// The hosts to apply it to, each as 008, antworker008 or antworker008.hosts.typesofants.org.
    /// Without any, every host ant-host-agent deploys to.
    #[arg(add = ArgValueCandidates::new(complete_hosts))]
    hosts: Vec<String>,
}

/// Where the boot units are, from the repository's root.
pub(crate) const UNITS_DIR: &str = "images";

/// Run on each host as root.
const APPLY_BOOT_UNIT_SH: &str = include_str!("apply-boot-unit.sh");

/// A boot unit from images/: its name, like `typesofants-cpu-performance.service`, and its file.
#[derive(Debug, PartialEq)]
pub(crate) struct BootUnit {
    pub name: String,
    pub content: String,
}

/// Every boot unit in `dir`, by name, in order.
pub(crate) fn boot_units(dir: &Path) -> Result<Vec<String>, anyhow::Error> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("typesofants-") && name.ends_with(".service"))
        .collect();
    names.sort();
    Ok(names)
}

/// The boot unit `asked` names in `dir`, with or without `.service`. Anything else, a path
/// included, is refused, naming the units there are.
pub(crate) fn boot_unit(dir: &Path, asked: &str) -> Result<BootUnit, anyhow::Error> {
    let name = match asked.ends_with(".service") {
        true => asked.to_string(),
        false => format!("{asked}.service"),
    };
    let units = boot_units(dir)?;
    anyhow::ensure!(
        units.contains(&name),
        "no boot unit {name} in {}, the units are {}",
        dir.display(),
        units.join(", ")
    );
    let content = std::fs::read_to_string(dir.join(&name))
        .with_context(|| format!("reading {}", dir.join(&name).display()))?;
    Ok(BootUnit { name, content })
}

/// apply-boot-unit.sh's arguments for `unit`: its name and its file, base64, neither with spaces.
pub(crate) fn script_args(unit: &BootUnit) -> [String; 2] {
    [
        unit.name.clone(),
        Base64::encode_string(unit.content.as_bytes()),
    ]
}

/// How applying a unit to one host went.
pub(crate) enum Outcome {
    /// The unit's state after, apply-boot-unit.sh's `key<TAB>value` lines, and how long it took.
    Applied(String, Duration),
    Failed(String),
}

pub async fn apply_boot_unit(cmd: ApplyBootUnitCmd) -> Result<(), anyhow::Error> {
    let root = GitState::new().context("failed to find git root")?.root;
    let unit = boot_unit(&root.join(UNITS_DIR), &cmd.unit)?;
    let hosts = remote::hosts(&root, &cmd.hosts)?;

    let password = remote::sudo_password()?;
    tracing::info!("Applying {} to {} host(s)...", unit.name, hosts.len());
    let args = script_args(&unit);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let outcomes = futures::future::join_all(hosts.iter().map(|host| async {
        let started = Instant::now();
        match remote::run_as_root(host, &password, APPLY_BOOT_UNIT_SH, &args).await {
            Ok(state) => Outcome::Applied(state, started.elapsed()),
            Err(why) => Outcome::Failed(why),
        }
    }))
    .await;

    let mut failed = 0;
    for (host, outcome) in hosts.iter().zip(outcomes) {
        if let Outcome::Failed(_) = outcome {
            failed += 1;
        }
        println!("{}", report_line(&host_address(host), &unit.name, &outcome));
    }
    anyhow::ensure!(failed == 0, "{failed} of {} host(s) failed", hosts.len());
    Ok(())
}

/// One line per host, as `ah system apply-boot-unit` reports it.
pub(crate) fn report_line(address: &str, unit: &str, outcome: &Outcome) -> String {
    match outcome {
        Outcome::Applied(state, took) => {
            let state: Vec<String> = state
                .lines()
                .filter_map(|line| line.split_once('\t'))
                .map(|(key, value)| format!("{key}={value}"))
                .collect();
            format!(
                "{address} applied {unit} {} {}ms",
                state.join(" "),
                took.as_millis()
            )
        }
        Outcome::Failed(why) => format!("{address} failed {unit}: {why}"),
    }
}

#[cfg(test)]
mod test {
    use std::{
        process::Command,
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    use super::{
        boot_unit, boot_units, report_line, script_args, BootUnit, Outcome, APPLY_BOOT_UNIT_SH,
    };

    fn units_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, content) in [
            ("typesofants-cpu-performance.service", "[Unit]\n"),
            ("typesofants-zswap-zsmalloc.service", "[Unit]\n"),
            ("hosts.describe.json", "{}\n"),
            ("ubuntu.img", ""),
        ] {
            std::fs::write(dir.path().join(name), content).unwrap();
        }
        dir
    }

    #[test]
    fn boot_units_are_images_typesofants_services_in_order() {
        let dir = units_dir();

        assert_eq!(
            boot_units(dir.path()).unwrap(),
            vec![
                "typesofants-cpu-performance.service",
                "typesofants-zswap-zsmalloc.service"
            ]
        );
    }

    #[test]
    fn boot_unit_is_named_with_or_without_service() {
        let dir = units_dir();
        let unit = BootUnit {
            name: "typesofants-cpu-performance.service".to_string(),
            content: "[Unit]\n".to_string(),
        };

        assert_eq!(
            boot_unit(dir.path(), "typesofants-cpu-performance").unwrap(),
            unit
        );
        assert_eq!(
            boot_unit(dir.path(), "typesofants-cpu-performance.service").unwrap(),
            unit
        );
    }

    #[test]
    fn boot_unit_refuses_what_isnt_one_naming_the_units() {
        let dir = units_dir();

        for asked in [
            "typesofants-nothing",
            "hosts.describe.json",
            "../images/typesofants-cpu-performance",
            "/etc/systemd/system/ssh",
        ] {
            let error = boot_unit(dir.path(), asked).unwrap_err().to_string();
            assert!(
                error.ends_with(
                    "the units are typesofants-cpu-performance.service, typesofants-zswap-zsmalloc.service"
                ),
                "{asked}: {error}"
            );
        }
    }

    #[test]
    fn report_line_says_the_units_state() {
        let outcome = Outcome::Applied(
            "active\tactive\nenabled\tenabled\n".to_string(),
            Duration::from_millis(1234),
        );

        assert_eq!(
            report_line(
                "antworker001.hosts.typesofants.org",
                "typesofants-cpu-performance.service",
                &outcome
            ),
            "antworker001.hosts.typesofants.org applied typesofants-cpu-performance.service active=active enabled=enabled 1234ms"
        );
    }

    #[test]
    fn report_line_says_why_it_failed() {
        let outcome = Outcome::Failed("sudo: 1 incorrect password attempt".to_string());

        assert_eq!(
            report_line(
                "antworker001.hosts.typesofants.org",
                "typesofants-cpu-performance.service",
                &outcome
            ),
            "antworker001.hosts.typesofants.org failed typesofants-cpu-performance.service: sudo: 1 incorrect password attempt"
        );
    }

    /// A host's Ubuntu release and systemd, booted as PID 1, see tests/boot-unit-host.
    struct Host {
        name: String,
    }

    impl Host {
        fn boot() -> Host {
            let context = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/boot-unit-host");
            let built = Command::new("docker")
                .args(["build", "-q", "-t", "anthill-boot-unit-host", context])
                .output()
                .unwrap();
            assert!(built.status.success(), "{built:?}");
            // Tests run at once in one process: each host is its own container.
            static HOSTS: AtomicUsize = AtomicUsize::new(0);
            let name = format!(
                "anthill-boot-unit-host-{}-{}",
                std::process::id(),
                HOSTS.fetch_add(1, Ordering::Relaxed)
            );
            // Not privileged: binfmt_misc isn't namespaced, and a privileged systemd could clear
            // the Docker VM's handlers, Rosetta's included. systemd needs only its cgroups and /run.
            let run = Command::new("docker")
                .args(["run", "-d", "--rm", "--name", &name, "--cgroupns=host"])
                .args(["-v", "/sys/fs/cgroup:/sys/fs/cgroup:rw"])
                .args(["--tmpfs", "/run", "--tmpfs", "/run/lock"])
                .arg("anthill-boot-unit-host")
                .output()
                .unwrap();
            assert!(run.status.success(), "{run:?}");
            let host = Host { name };
            for _ in 0..60 {
                let state = host.sh("systemctl is-system-running || true");
                if matches!(state.trim(), "running" | "degraded") {
                    return host;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            panic!("systemd never booted in {}", host.name);
        }

        /// Runs a command as root, its stdout.
        fn sh(&self, command: &str) -> String {
            let output = Command::new("docker")
                .args(["exec", &self.name, "bash", "-c", command])
                .output()
                .unwrap();
            String::from_utf8_lossy(&output.stdout).into_owned()
        }

        /// Runs apply-boot-unit.sh as root, as `ah system apply-boot-unit` does, for `unit`.
        fn apply(&self, unit: &BootUnit) -> std::process::Output {
            let [name, content] = script_args(unit);
            Command::new("docker")
                .args([
                    "exec",
                    &self.name,
                    "bash",
                    "-c",
                    APPLY_BOOT_UNIT_SH,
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

    /// A oneshot unit like images/' own, writing `word` where the test reads it.
    fn writes(word: &str) -> BootUnit {
        BootUnit {
            name: "typesofants-test.service".to_string(),
            content: format!(
                "[Unit]\nDescription=test\n\n[Service]\nType=oneshot\nRemainAfterExit=yes\n\
                 ExecStart=/bin/sh -c 'echo {word} >> /var/tmp/ran'\n\n\
                 [Install]\nWantedBy=multi-user.target\n"
            ),
        }
    }

    #[test]
    fn apply_boot_unit_sh_installs_enables_and_starts_it_then_runs_it_again_as_changed() {
        let host = Host::boot();

        let first = host.apply(&writes("first"));
        assert!(first.status.success(), "{first:?}");
        assert_eq!(
            String::from_utf8_lossy(&first.stdout),
            "active\tactive\nenabled\tenabled\n"
        );
        assert_eq!(
            host.sh("stat -c %a /etc/systemd/system/typesofants-test.service"),
            "644\n"
        );
        assert_eq!(host.sh("cat /var/tmp/ran"), "first\n");

        let second = host.apply(&writes("second"));
        assert!(second.status.success(), "{second:?}");
        assert_eq!(host.sh("cat /var/tmp/ran"), "first\nsecond\n");
        assert_eq!(
            host.sh(
                "readlink /etc/systemd/system/multi-user.target.wants/typesofants-test.service"
            ),
            "/etc/systemd/system/typesofants-test.service\n"
        );
    }

    #[test]
    fn apply_boot_unit_sh_fails_saying_why_a_unit_didnt_start() {
        let host = Host::boot();
        let unit = BootUnit {
            name: "typesofants-test.service".to_string(),
            content: "[Service]\nType=oneshot\nExecStart=/bin/false\n\n\
                      [Install]\nWantedBy=multi-user.target\n"
                .to_string(),
        };

        let output = host.apply(&unit);
        assert!(!output.status.success(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("typesofants-test.service"), "{stderr}");
        assert!(stderr.contains("status=1/FAILURE"), "{stderr}");
    }
}
