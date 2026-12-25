use std::process::Command;

/// ah's stderr is its own logs, read beside its output: a command that logs nothing prints
/// nothing there, not a line saying logs started.
#[test]
fn ah_prints_nothing_to_stderr_for_a_command_that_logs_nothing() {
    let output = Command::new(env!("CARGO_BIN_EXE_anthill"))
        .args(["tool", "db", "--help"])
        .output()
        .unwrap();

    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
}
