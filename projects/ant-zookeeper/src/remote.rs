//! Running a script on the fleet's hosts over SSH, with the laptop's typesofants key: as root, with
//! the ant user's sudo password, or as ant itself, which needs none.

use std::process::Stdio;

use ant_library::services::host_address;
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

/// Runs `script` on `host` as root, with `args`, each without spaces. Its stdout, or why it failed.
pub async fn run_as_root(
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
pub async fn run_as_ant(host: &str, script: &str, args: &[&str]) -> Result<String, String> {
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
        .map_err(|e| format!("running ssh: {}", ant_library::errors::chain(&e)))?;
    let mut input = child.stdin.take().expect("stdin is piped");
    input
        .write_all(stdin.as_bytes())
        .await
        .map_err(|e| format!("writing to ssh: {}", ant_library::errors::chain(&e)))?;
    drop(input);

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| format!("waiting on ssh: {}", ant_library::errors::chain(&e)))?;
    if !output.status.success() {
        return Err(failure(
            &String::from_utf8_lossy(&output.stderr),
            output.status.code(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Why a run failed: the last thing ssh, sudo or the script said, or how it exited.
fn failure(stderr: &str, status: Option<i32>) -> String {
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
    use super::failure;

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
