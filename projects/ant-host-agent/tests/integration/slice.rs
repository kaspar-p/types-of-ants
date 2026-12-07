use ant_host_agent::systemd::{slice::ensure_slice, Systemd, SLICE_NAME};
use stdext::function_name;
use tracing_test::traced_test;

use crate::fixture::{TestFixture, Unit};

fn running() -> Option<Unit> {
    Some(Unit {
        enabled: true,
        loaded: true,
        active: "active".to_string(),
        running: None,
    })
}

#[traced_test]
#[tokio::test]
async fn ensure_slice_creates_the_slice_on_a_new_host() {
    let fixture = TestFixture::new(function_name!()).await;

    ensure_slice(fixture.systemd.as_ref(), &fixture.archive_root_dir)
        .await
        .unwrap();

    assert_eq!(fixture.systemd.unit(SLICE_NAME), running());
}

/// Like antworker007's: the slice ran for months after its unit file went, until a reload made
/// it not-found and no service in it could start again.
#[traced_test]
#[tokio::test]
async fn ensure_slice_restores_a_slice_whose_unit_file_is_gone() {
    let fixture = TestFixture::new(function_name!()).await;
    fixture.systemd.lose_unit_file(SLICE_NAME);
    fixture.systemd.reload().await.unwrap();

    ensure_slice(fixture.systemd.as_ref(), &fixture.archive_root_dir)
        .await
        .unwrap();

    assert_eq!(fixture.systemd.unit(SLICE_NAME), running());
}
