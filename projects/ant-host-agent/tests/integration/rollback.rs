use std::path::Path;

use ant_host_agent::{
    installation::{mark_last_good, roll_back, RollBack},
    systemd::Systemd,
};
use stdext::function_name;
use tracing_test::traced_test;

use crate::fixture::TestFixture;

const UNIT: &str = "ant-host-agent.service";

/// The agent installed at `installations`, `current` at the last, failed like a version that can't
/// start.
async fn agent(fixture: &TestFixture, installations: &[&str]) -> std::path::PathBuf {
    let service_dir = fixture.install_root_dir.join("ant-host-agent");
    for installation in installations {
        std::fs::create_dir_all(service_dir.join(installation)).unwrap();
    }
    let current = installations.last().unwrap();
    std::os::unix::fs::symlink(service_dir.join(current), service_dir.join("current")).unwrap();
    fixture
        .systemd
        .enable_unit_file(&write_unit(&fixture.unit_dir))
        .await
        .unwrap();
    fixture.systemd.reload().await.unwrap();
    fixture.systemd.crash_on_start(current);
    fixture
        .systemd
        .restart_unit(UNIT)
        .await
        .unwrap()
        .unwrap_err();
    service_dir
}

fn write_unit(unit_dir: &Path) -> std::path::PathBuf {
    let path = unit_dir.join(UNIT);
    std::fs::write(&path, "").unwrap();
    path
}

#[traced_test]
#[tokio::test]
async fn roll_back_runs_the_last_good_agent_again() {
    let fixture = TestFixture::new(function_name!()).await;
    let service_dir = agent(&fixture, &["v1.1", "v2.1"]).await;
    mark_last_good(&service_dir, &service_dir.join("v1.1")).unwrap();

    let rolled_back = roll_back(fixture.systemd.as_ref(), &fixture.install_root_dir)
        .await
        .unwrap();

    assert_eq!(rolled_back, RollBack::Running);
    assert_eq!(
        fixture.systemd.unit(UNIT).unwrap().running.as_deref(),
        Some("v1.1")
    );
}

#[traced_test]
#[tokio::test]
async fn roll_back_leaves_a_failing_last_good_agent_alone() {
    let fixture = TestFixture::new(function_name!()).await;
    let service_dir = agent(&fixture, &["v1.1"]).await;
    mark_last_good(&service_dir, &service_dir.join("v1.1")).unwrap();

    let rolled_back = roll_back(fixture.systemd.as_ref(), &fixture.install_root_dir)
        .await
        .unwrap();

    assert_eq!(rolled_back, RollBack::NothingStarted);
    assert_eq!(fixture.systemd.unit(UNIT).unwrap().active, "failed");
}

#[traced_test]
#[tokio::test]
async fn roll_back_without_a_last_good_agent_does_nothing() {
    let fixture = TestFixture::new(function_name!()).await;
    agent(&fixture, &["v1.1"]).await;

    let rolled_back = roll_back(fixture.systemd.as_ref(), &fixture.install_root_dir)
        .await
        .unwrap();

    assert_eq!(rolled_back, RollBack::NothingStarted);
    assert_eq!(fixture.systemd.unit(UNIT).unwrap().active, "failed");
}
