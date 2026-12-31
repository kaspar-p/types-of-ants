//! ant-identity as spiffe-helper runs it, on the files a test CA issued.

use std::process::Command;

use ant_library::{identity::KEY_FILE, tls::Files};
use ant_library_test::tls_fixture::Ca;
use tempfile::TempDir;

fn run(issued: &TempDir, tls: &TempDir) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ant-identity"))
        .arg(issued.path())
        .arg(tls.path())
        .output()
        .unwrap()
}

#[test]
fn ant_identity_publishes_the_issued_certificate() {
    let issued = Ca::new("test root").issue("service.ant-sawmill.infra");
    let tls = TempDir::new().unwrap();

    let output = run(&issued, &tls);

    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        Files::new(tls.path()).name().unwrap(),
        "service.ant-sawmill.infra"
    );
}

/// spiffe-helper failed partway, or the files are from somewhere else: what's published stays.
#[test]
fn ant_identity_fails_and_publishes_nothing_without_a_key() {
    let ca = Ca::new("test root");
    let issued = ca.issue("service.ant-sawmill.infra");
    let tls = TempDir::new().unwrap();
    assert!(run(&issued, &tls).status.success());
    ca.issue_into("service.renewed.infra", issued.path());
    std::fs::remove_file(issued.path().join(KEY_FILE)).unwrap();

    let output = run(&issued, &tls);

    assert!(!output.status.success(), "{output:?}");
    assert_eq!(
        Files::new(tls.path()).name().unwrap(),
        "service.ant-sawmill.infra"
    );
}
