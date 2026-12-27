use std::os::unix::fs::PermissionsExt;

use ant_host_agent::routes::secret::{DeleteSecretRequest, GetSecretResponse};
use hyper::StatusCode;
use stdext::function_name;
use tokio::test;
use tracing_test::traced_test;

use crate::fixture::TestFixture;

fn put_url(service_id: &str, name: &str) -> String {
    format!("/secret/secret?service_id={service_id}&name={name}")
}

fn delete(service_id: &str, name: &str) -> DeleteSecretRequest {
    DeleteSecretRequest {
        service_id: service_id.to_string(),
        name: name.to_string(),
    }
}

fn mode(path: &std::path::Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
#[traced_test]
async fn secret_returns_200_written_readable_only_by_root() {
    let fixture = TestFixture::new(function_name!()).await;

    let response = fixture
        .client
        .post(&put_url("ant-on-the-web", "jwt"))
        .body("hunter2".as_bytes().to_vec())
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let service_dir = fixture.credstore_dir.join("ant-on-the-web");
    let file = service_dir.join("jwt.secret");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "hunter2");
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(&service_dir), 0o700);
}

/// A secret's value never reaches the logs, which every host ships to ant-sawmill.
#[test]
#[traced_test]
async fn secret_returns_200_value_never_logged() {
    let fixture = TestFixture::new(function_name!()).await;

    let response = fixture
        .client
        .post(&put_url("ant-on-the-web", "jwt"))
        .body("sentinel-xk9z-value".as_bytes().to_vec())
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(!logs_contain("sentinel-xk9z-value"));
}

#[test]
#[traced_test]
async fn secret_returns_200_overwritten() {
    let fixture = TestFixture::new(function_name!()).await;

    for value in ["old", "new"] {
        let response = fixture
            .client
            .post(&put_url("ant-on-the-web", "jwt"))
            .body(value.as_bytes().to_vec())
            .send()
            .await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    let file = fixture
        .credstore_dir
        .join("ant-on-the-web")
        .join("jwt.secret");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
    assert_eq!(mode(&file), 0o600);
}

#[test]
#[traced_test]
async fn secret_returns_200_exists_without_the_value() {
    let fixture = TestFixture::new(function_name!()).await;
    fixture
        .client
        .post(&put_url("ant-on-the-web", "jwt"))
        .body("hunter2".as_bytes().to_vec())
        .send()
        .await;

    let response = fixture
        .client
        .get("/secret/secret?service_id=ant-on-the-web&name=jwt")
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.text().await;
    assert!(!body.contains("hunter2"), "leaked the value: {body}");
    let body: GetSecretResponse = serde_json::from_str(&body).unwrap();
    assert!(body.exists);
}

#[test]
#[traced_test]
async fn secret_returns_200_does_not_exist() {
    let fixture = TestFixture::new(function_name!()).await;

    let response = fixture
        .client
        .get("/secret/secret?service_id=ant-on-the-web&name=jwt")
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let body: GetSecretResponse = response.json().await;
    assert!(!body.exists);
}

#[test]
#[traced_test]
async fn secret_returns_200_deleted() {
    let fixture = TestFixture::new(function_name!()).await;
    fixture
        .client
        .post(&put_url("ant-on-the-web", "jwt"))
        .body("hunter2".as_bytes().to_vec())
        .send()
        .await;

    let response = fixture
        .client
        .delete("/secret/secret")
        .json(&delete("ant-on-the-web", "jwt"))
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(!fixture
        .credstore_dir
        .join("ant-on-the-web")
        .join("jwt.secret")
        .exists());
    let body: GetSecretResponse = fixture
        .client
        .get("/secret/secret?service_id=ant-on-the-web&name=jwt")
        .send()
        .await
        .json()
        .await;
    assert!(!body.exists);
}

#[test]
#[traced_test]
async fn secret_returns_200_deleted_when_missing() {
    let fixture = TestFixture::new(function_name!()).await;

    let response = fixture
        .client
        .delete("/secret/secret")
        .json(&delete("ant-on-the-web", "jwt"))
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
}

#[test]
#[traced_test]
async fn secret_returns_400_path_traversal_service_id() {
    let fixture = TestFixture::new(function_name!()).await;

    let response = fixture
        .client
        .post(&put_url("../escaped", "jwt"))
        .body("hunter2".as_bytes().to_vec())
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(!fixture.test_root_dir.join("escaped").exists());
}

#[test]
#[traced_test]
async fn secret_returns_400_path_traversal_name() {
    let fixture = TestFixture::new(function_name!()).await;

    let response = fixture
        .client
        .post(&put_url("ant-on-the-web", "../../escaped"))
        .body("hunter2".as_bytes().to_vec())
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(!fixture.test_root_dir.join("escaped.secret").exists());
}

/// Secrets are key material as often as text, the host stores exactly the bytes it was sent.
#[test]
#[traced_test]
async fn secret_returns_200_written_binary() {
    let fixture = TestFixture::new(function_name!()).await;
    let key: Vec<u8> = vec![0xff, 0x00, 0xfe, 0x80, 0x0a];

    let response = fixture
        .client
        .post(&put_url("ant-backing-it-up", "ant_backing_it_up_key"))
        .body(key.clone())
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let file = fixture
        .credstore_dir
        .join("ant-backing-it-up")
        .join("ant_backing_it_up_key.secret");
    assert_eq!(std::fs::read(&file).unwrap(), key);
}
