use reqwest::StatusCode;

use crate::fixture::{Artifact, Host, RELOADING};

/// A deploy runs the new version even of a service whose unit can reload, as one with tls.reload
/// can: reloading would leave the version before running, its process and its config.
#[tokio::test]
async fn enable_service_returns_200_runs_the_new_version_of_a_service_that_reloads() {
    let host = Host::new(&Artifact::good("e2e-1")).await;
    host.deploy(&Artifact::reloading("r-1")).await.unwrap();
    host.wait_for(RELOADING, "r-1").await;

    let status = host.deploy(&Artifact::reloading("r-2")).await;

    assert_eq!(status.ok(), Some(StatusCode::OK));
    host.wait_for(RELOADING, "r-2").await;
}
