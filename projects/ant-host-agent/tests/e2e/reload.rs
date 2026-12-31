use reqwest::StatusCode;

use crate::fixture::{Artifact, Host, ISSUED, RELOADING};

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

/// A renewal reaches a service whose program reads its certificate only when told to, once all of
/// it is published. spiffe-helper starting again writes the files again, as a renewal does.
#[tokio::test]
async fn enable_service_returns_200_reloads_a_service_when_its_certificate_is_renewed() {
    let host = Host::new(&Artifact::good("e2e-1")).await;
    assert_eq!(
        host.deploy(&Artifact::reloading("r-1")).await.ok(),
        Some(StatusCode::OK)
    );
    host.wait_for(RELOADING, "r-1").await;

    // Text after the PEM block, which only this renewal's certificate ends with.
    host.sh(&format!(
        "echo renewed >>{ISSUED}/cert.pem && systemctl restart {RELOADING}-identity.service"
    ))
    .await;

    host.until_line(
        &format!("/home/ant/persist/{RELOADING}/reloads.log"),
        "renewed",
    )
    .await;
}
