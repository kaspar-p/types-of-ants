use reqwest::StatusCode;

use crate::fixture::{Artifact, Host, SUPERVISING};

/// A deploy stops the version before by telling its program alone, as a program with children,
/// like ant-lumberjack's consul-template and Vector, stops them in its own order: a child signalled
/// by systemd too stops mid-work, like Vector's journalctl cutting a record in half.
#[tokio::test]
async fn enable_service_returns_200_lets_the_version_before_stop_its_own_children() {
    let host = Host::new(&Artifact::good("e2e-1")).await;
    let log = format!("/home/ant/persist/{SUPERVISING}/stops.log");
    host.deploy(&Artifact::supervising("s-1")).await.unwrap();
    host.until_line(&log, "s-1 ready").await;

    let status = host.deploy(&Artifact::supervising("s-2")).await;

    assert_eq!(status.ok(), Some(StatusCode::OK));
    host.until_line(&log, "s-2 ready").await;
    let stops: Vec<String> = host
        .sh(&format!("grep '^s-1 ' {log}"))
        .await
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(stops, ["s-1 ready", "s-1 stopped by its parent"]);
}
