//! Running a script on the fleet's hosts over SSH: as root, as the ant user with its sudo password,
//! for every `ah system` command, or as ant itself, for `ah tool notary`.

use std::{path::Path, process::Stdio};

use ant_library::services::{host_address, host_id, Services};
use anyhow::Context;
use tokio::io::AsyncWriteExt;

/// Run by the ant user's login shell. It reads the password's line, the arguments' line, then the
/// script, from stdin, and hands only the password to sudo: the script's own stdin is then empty,
/// so nothing it runs can read the script, or the password. The arguments are the script's, words
/// that split on spaces.
const REMOTE_COMMAND: &str = r#"IFS= read -r password; IFS= read -r args; script="$(cat)"; printf '%s\n' "$password" | sudo -S -p '' bash -c "$script" ant-host $args"#;

/// Run by the ant user's login shell, like REMOTE_COMMAND without sudo: the arguments' line, then the
/// script, from stdin, which the script itself then can't read.
const REMOTE_COMMAND_AS_ANT: &str =
    r#"IFS= read -r args; script="$(cat)"; bash -c "$script" ant-host $args </dev/null"#;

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

/// Runs `script` on `host` as root, with `args`, each without spaces. Its stdout, or why it failed.
pub(crate) async fn run_as_root(
    host: &str,
    password: &str,
    script: &str,
    args: &[&str],
) -> Result<String, String> {
    run(
        host,
        REMOTE_COMMAND,
        format!("{password}\n{}\n{script}", args.join(" ")),
    )
    .await
}

/// Runs `script` on `host` as the ant user, with `args`, each without spaces. Its stdout, or why it
/// failed.
pub(crate) async fn run_as_ant(host: &str, script: &str, args: &[&str]) -> Result<String, String> {
    run(
        host,
        REMOTE_COMMAND_AS_ANT,
        format!("{}\n{script}", args.join(" ")),
    )
    .await
}

/// Runs `command` in the ant user's login shell on `host`, with `stdin`.
async fn run(host: &str, command: &str, stdin: String) -> Result<String, String> {
    let home = std::env::var("HOME").map_err(|_| "HOME is not set".to_string())?;
    let mut child = tokio::process::Command::new("ssh")
        // An unknown host key or a missing key fails, never prompts.
        .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-i"])
        .arg(format!("{home}/.ssh/id_typesofants_ed25519"))
        .arg(format!("ant@{}", host_address(host)))
        .arg(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("running ssh: {e}"))?;
    let mut input = child.stdin.take().expect("stdin is piped");
    input
        .write_all(stdin.as_bytes())
        .await
        .map_err(|e| format!("writing to ssh: {e}"))?;
    drop(input);

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| format!("waiting on ssh: {e}"))?;
    if !output.status.success() {
        return Err(failure(
            &String::from_utf8_lossy(&output.stderr),
            output.status.code(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Why a run failed: the last thing ssh, sudo or the script said, or how it exited.
pub(crate) fn failure(stderr: &str, status: Option<i32>) -> String {
    match stderr.lines().map(str::trim).rfind(|line| !line.is_empty()) {
        Some(line) => line.to_string(),
        None => match status {
            Some(code) => format!("exit {code}"),
            None => "killed by a signal".to_string(),
        },
    }
}

#[cfg(test)]
mod test {
    use ant_library::services::Services;
    use serde_json::json;

    use super::{failure, fleet};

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

    #[test]
    fn failure_is_the_last_line_said() {
        let stderr = "[antworker001] hardware\nsudo: 1 incorrect password attempt\n\n";

        assert_eq!(
            failure(stderr, Some(1)),
            "sudo: 1 incorrect password attempt"
        );
    }

    #[test]
    fn failure_without_a_word_is_how_it_exited() {
        assert_eq!(failure("", Some(255)), "exit 255");
        assert_eq!(failure("  \n", None), "killed by a signal");
    }
}
