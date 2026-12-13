use reqwest::StatusCode;

use crate::fixture::{Artifact, Host};

#[tokio::test]
async fn enable_service_returns_202_restarts_the_agent_on_its_new_version() {
    let host = Host::new(&Artifact::good("e2e-1")).await;

    let status = host.deploy(&Artifact::good("e2e-2")).await;

    assert_eq!(status.ok(), Some(StatusCode::ACCEPTED));
    host.wait_for_agent("e2e-2").await;
}

/// The agent's socket outlives its process: connections queue until the new one accepts, and the
/// old one answers what it already accepted before it exits.
#[tokio::test]
async fn enable_service_returns_202_refuses_no_request_while_the_agent_restarts() {
    let host = Host::new(&Artifact::good("e2e-1")).await;
    let pings = host.ping_continuously().await;

    let status = host.deploy(&Artifact::good("e2e-2")).await;
    host.wait_for_agent("e2e-2").await;

    let (sent, failures) = pings.stop().await;
    assert_eq!(status.ok(), Some(StatusCode::ACCEPTED));
    assert!(sent > 10, "only {sent} pings");
    assert!(
        failures.is_empty(),
        "{} of {sent} pings failed, the first: {:?}",
        failures.len(),
        failures.first()
    );
}

#[tokio::test]
async fn enable_service_returns_202_runs_the_agent_before_when_the_new_one_cant_start() {
    let host = Host::new(&Artifact::good("e2e-1")).await;

    let status = host.deploy(&Artifact::foreign("e2e-2")).await;

    assert_eq!(status.ok(), Some(StatusCode::ACCEPTED));
    host.wait_for_agent("e2e-1").await;
}

#[tokio::test]
async fn enable_service_returns_202_runs_the_last_agent_that_started_when_the_new_one_cant() {
    let host = Host::new(&Artifact::good("e2e-1")).await;
    host.deploy(&Artifact::good("e2e-2")).await.unwrap();
    host.wait_for_agent("e2e-2").await;

    let status = host.deploy(&Artifact::foreign("e2e-3")).await;

    assert_eq!(status.ok(), Some(StatusCode::ACCEPTED));
    host.wait_for_agent("e2e-2").await;
}
