//! The fleet's hosts `ah system` commands run on, and the sudo password they run as root with, over
//! ant-zookeeper's SSH runner.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use ant_library::services::{host_address, host_id, Services};
use anyhow::Context;

pub(crate) use ant_zookeeper::remote::run_as_root;

/// The hosts named, each as 008, antworker008 or antworker008.hosts.typesofants.org, in order and
/// once each. Without any, every host ant-host-agent deploys to.
pub(crate) fn hosts(root: &Path, named: &[String]) -> Result<Vec<String>, anyhow::Error> {
    let mut hosts: Vec<String> = match named.is_empty() {
        true => fleet(
            &Services::from_path(&root.join("services.json")).context("reading services.json")?,
        ),
        false => named.iter().map(|host| host_id(host)).collect(),
    };
    hosts.sort();
    hosts.dedup();
    Ok(hosts)
}

/// Every host ant-host-agent deploys to.
pub(crate) fn fleet(services: &Services) -> Vec<String> {
    services.hosts().map(|(id, _)| id.to_string()).collect()
}

/// The ant user's sudo password, asked once: it's the same on every host.
pub(crate) fn sudo_password() -> Result<String, anyhow::Error> {
    rpassword::prompt_password("sudo password for ant: ").context("reading the sudo password")
}

/// How installing a file on one host went.
pub(crate) enum Outcome {
    /// Its state after, the script's `key<TAB>value` lines, and how long it took.
    Applied(String, Duration),
    Failed(String),
}

/// Runs `script` with `args` as root on every host at once, after asking for the sudo password,
/// then prints a line per host of how applying `file` went. Fails when any host did.
pub(crate) async fn apply(
    hosts: &[String],
    file: &str,
    script: &str,
    args: &[String],
) -> Result<(), anyhow::Error> {
    let password = sudo_password()?;
    tracing::info!("Applying {file} to {} host(s)...", hosts.len());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let outcomes = futures::future::join_all(hosts.iter().map(|host| async {
        let started = Instant::now();
        match run_as_root(host, &password, script, &args).await {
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
        println!("{}", report_line(&host_address(host), file, &outcome));
    }
    anyhow::ensure!(failed == 0, "{failed} of {} host(s) failed", hosts.len());
    Ok(())
}

/// One line per host, as `ah system apply-*` reports it.
pub(crate) fn report_line(address: &str, file: &str, outcome: &Outcome) -> String {
    match outcome {
        Outcome::Applied(state, took) => {
            let state: Vec<String> = state
                .lines()
                .filter_map(|line| line.split_once('\t'))
                .map(|(key, value)| format!("{key}={value}"))
                .collect();
            format!(
                "{address} applied {file} {} {}ms",
                state.join(" "),
                took.as_millis()
            )
        }
        Outcome::Failed(why) => format!("{address} failed {file}: {why}"),
    }
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use ant_library::services::Services;
    use serde_json::json;

    use super::{fleet, report_line, Outcome};

    #[test]
    fn report_line_says_the_files_state() {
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

    #[test]
    fn fleet_is_every_active_deployable_host_in_order() {
        let services: Services = serde_json::from_value(json!({
            "hosts": {
                "antworker002": { "auto_deployable": true, "architecture": "aarch64", "services": [] },
                "antworker001": { "auto_deployable": true, "architecture": "aarch64", "services": [] },
                "antworker000": {
                    "inactive": true, "auto_deployable": true, "architecture": "aarch64", "services": []
                },
                "greg01": { "auto_deployable": false, "architecture": "x86_64", "services": [] }
            }
        }))
        .unwrap();

        assert_eq!(fleet(&services), vec!["antworker001", "antworker002"]);
    }
}
