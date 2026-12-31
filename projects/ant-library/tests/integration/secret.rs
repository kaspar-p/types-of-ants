use std::path::PathBuf;

use ant_library::secret::{
    format::{Bytes32, Text},
    load_secret, load_secret_file,
};
use tokio::test;
use tracing_test::traced_test;

fn setup() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("tests")
        .join("integration")
        .join("test-secrets");
    unsafe {
        std::env::set_var("TYPESOFANTS_SECRET_DIR", dir);
    }
}

#[test]
#[traced_test]
async fn reads_from_no_extension() {
    setup();

    let content = load_secret("secret-no-extension")
        .unwrap()
        .parse::<Text>()
        .unwrap()
        .0;
    assert_eq!(content, "secret-content-here-no-extension");
}

#[test]
#[traced_test]
async fn reads_from_extension() {
    setup();

    let content = load_secret("secret-extension")
        .unwrap()
        .parse::<Text>()
        .unwrap()
        .0;
    assert_eq!(content, "secret-content-here-from-extension");
}

#[test]
#[traced_test]
async fn prefers_extension_over_without() {
    setup();

    let content = load_secret("secret-both")
        .unwrap()
        .parse::<Text>()
        .unwrap()
        .0;
    assert_eq!(content, "content1");
}

/// A secret read as the wrong format says which secret it was.
#[test]
#[traced_test]
async fn parse_names_the_secret_it_refuses() {
    setup();

    let err = load_secret("secret-extension")
        .unwrap()
        .parse::<Bytes32>()
        .unwrap_err();
    let err = ant_library::errors::chain(&err);
    assert!(err.contains("secret-extension"), "{err}");
}

/// A Compose secret is read by the path its variable names, like POSTGRES_PASSWORD_FILE.
#[test]
#[traced_test]
async fn reads_a_secret_by_its_path() {
    let path = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("tests")
        .join("integration")
        .join("test-secrets")
        .join("secret-extension.secret");

    let content = load_secret_file(&path).unwrap().parse::<Text>().unwrap().0;
    assert_eq!(content, "secret-content-here-from-extension");
}
