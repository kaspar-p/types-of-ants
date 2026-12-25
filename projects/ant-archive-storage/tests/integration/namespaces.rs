//! Namespaces: `main`, ant-archive's, at `/{key}`, and system ones like `.sys-bootstrap`, at
//! `/.sys-bootstrap/{key}`. A user reaches only the namespaces its line in the auth secret grants,
//! and no request, a listing included, reaches another namespace's blobs.

use ant_archive_storage_client::ListBlobsResponse;
use http::StatusCode;
use stdext::function_name;
use tracing_test::traced_test;

use crate::fixture::{test_router_auth, test_router_no_auth, TestFixture};

/// user:test-password, granted only `main`.
const MAIN_USER: &str = "Basic dXNlcjp0ZXN0LXBhc3N3b3Jk";
/// sys-only:sys-password, granted only `.sys-bootstrap`.
const SYS_USER: &str = "Basic c3lzLW9ubHk6c3lzLXBhc3N3b3Jk";
/// both:sys-password, granted `main` and `.sys-bootstrap`.
const BOTH_USER: &str = "Basic Ym90aDpzeXMtcGFzc3dvcmQ=";
/// two-sys:sys-password, granted `.sys-bootstrap` and `.sys-other`.
const TWO_SYS_USER: &str = "Basic dHdvLXN5czpzeXMtcGFzc3dvcmQ=";

/// `key` with its slashes escaped, as a path segment.
fn segment(key: &str) -> String {
    key.replace('/', "%2F")
}

async fn put(fixture: &TestFixture, auth: &str, path: &str) -> StatusCode {
    let (outer, tek) = fixture.make_outer_blob(path.as_bytes());
    fixture
        .client
        .put(path)
        .header("Authorization", auth)
        .header("X-Ant-Tek", &tek)
        .body(outer)
        .send()
        .await
        .status()
}

async fn list(fixture: &TestFixture, auth: &str, path: &str) -> ListBlobsResponse {
    let res = fixture
        .client
        .get(path)
        .header("Authorization", auth)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK, "listing {path}");
    res.json().await
}

fn keys(listing: &ListBlobsResponse) -> Vec<String> {
    let mut keys: Vec<String> = listing
        .blobs
        .iter()
        .map(|b| b.key.clone().expect("every blob has its key"))
        .collect();
    keys.sort();
    keys
}

#[tokio::test]
#[traced_test]
async fn put_blob_returns_201_sys_bootstrap() {
    let fixture = test_router_no_auth(function_name!()).await;

    assert_eq!(
        put(&fixture, SYS_USER, "/.sys-bootstrap/my-key").await,
        StatusCode::CREATED
    );

    let res = fixture
        .client
        .get("/.sys-bootstrap/my-key")
        .header("Authorization", SYS_USER)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let (outer, _) = fixture.make_outer_blob(b"/.sys-bootstrap/my-key");
    assert_eq!(res.bytes().await.len(), outer.len());
}

/// A key with slashes, like a backup's, is one escaped segment.
#[tokio::test]
#[traced_test]
async fn put_blob_returns_201_key_with_slashes() {
    let fixture = test_router_no_auth(function_name!()).await;
    let key = "ant-backing-it-up/backups/ant-archive-db/pgdumpbackup.1.bak.sql.zst.age";

    let path = format!("/.sys-bootstrap/{}", segment(key));
    assert_eq!(put(&fixture, SYS_USER, &path).await, StatusCode::CREATED);

    let res = fixture
        .client
        .head(&path)
        .header("Authorization", SYS_USER)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        keys(&list(&fixture, SYS_USER, "/.sys-bootstrap/").await),
        vec![key]
    );
}

#[tokio::test]
#[traced_test]
async fn put_blob_returns_401_sys_namespace_not_granted() {
    let fixture = test_router_no_auth(function_name!()).await;

    assert_eq!(
        put(&fixture, MAIN_USER, "/.sys-bootstrap/my-key").await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
#[traced_test]
async fn put_blob_returns_400_main_key_starts_with_sys() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    for path in ["/.sys-bootstrap", "/.sys-anything"] {
        assert_eq!(
            put(&fixture, &auth, path).await,
            StatusCode::BAD_REQUEST,
            "{path}"
        );
    }
}

/// A namespace is a name, never a path.
#[tokio::test]
#[traced_test]
async fn put_blob_returns_400_not_a_namespace() {
    let fixture = test_router_no_auth(function_name!()).await;

    for path in [
        "/blobs-dir/my-key",
        "/.sys-/my-key",
        "/.sys-UPPER/my-key",
        "/.sys-a.b/my-key",
        "/..%2F.sys-bootstrap/my-key",
        "/.sys-bootstrap%2F..%2F..%2Fetc/my-key",
    ] {
        assert_eq!(
            put(&fixture, BOTH_USER, path).await,
            StatusCode::BAD_REQUEST,
            "{path}"
        );
    }
}

#[tokio::test]
#[traced_test]
async fn get_blob_returns_401_other_users_namespace() {
    let fixture = test_router_no_auth(function_name!()).await;
    assert_eq!(
        put(&fixture, MAIN_USER, "/in-main").await,
        StatusCode::CREATED
    );
    assert_eq!(
        put(&fixture, SYS_USER, "/.sys-bootstrap/in-sys").await,
        StatusCode::CREATED
    );

    for (auth, path) in [
        (MAIN_USER, "/.sys-bootstrap/in-sys"),
        (SYS_USER, "/in-main"),
    ] {
        let res = fixture
            .client
            .get(path)
            .header("Authorization", auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
}

/// The same key in two namespaces is two blobs.
#[tokio::test]
#[traced_test]
async fn delete_blob_returns_200_only_its_namespace() {
    let fixture = test_router_no_auth(function_name!()).await;
    assert_eq!(
        put(&fixture, BOTH_USER, "/same-key").await,
        StatusCode::CREATED
    );
    assert_eq!(
        put(&fixture, BOTH_USER, "/.sys-bootstrap/same-key").await,
        StatusCode::CREATED
    );

    let res = fixture
        .client
        .delete("/.sys-bootstrap/same-key")
        .header("Authorization", BOTH_USER)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    for (path, status) in [
        ("/same-key", StatusCode::OK),
        ("/.sys-bootstrap/same-key", StatusCode::NOT_FOUND),
    ] {
        let res = fixture
            .client
            .get(path)
            .header("Authorization", BOTH_USER)
            .send()
            .await;
        assert_eq!(res.status(), status, "{path}");
    }
    assert!(list(&fixture, BOTH_USER, "/.sys-bootstrap/")
        .await
        .blobs
        .is_empty());
}

#[tokio::test]
#[traced_test]
async fn list_blobs_returns_200_main_excludes_sys_namespaces() {
    let fixture = test_router_no_auth(function_name!()).await;
    assert_eq!(
        put(&fixture, BOTH_USER, "/in-main").await,
        StatusCode::CREATED
    );
    assert_eq!(
        put(&fixture, BOTH_USER, "/.sys-bootstrap/in-sys").await,
        StatusCode::CREATED
    );

    assert_eq!(keys(&list(&fixture, BOTH_USER, "/").await), vec!["in-main"]);
}

#[tokio::test]
#[traced_test]
async fn list_blobs_returns_200_sys_namespace_excludes_main() {
    let fixture = test_router_no_auth(function_name!()).await;
    assert_eq!(
        put(&fixture, BOTH_USER, "/in-main").await,
        StatusCode::CREATED
    );
    assert_eq!(
        put(&fixture, BOTH_USER, "/.sys-bootstrap/in-sys").await,
        StatusCode::CREATED
    );

    assert_eq!(
        keys(&list(&fixture, BOTH_USER, "/.sys-bootstrap/").await),
        vec!["in-sys"]
    );
}

#[tokio::test]
#[traced_test]
async fn list_blobs_returns_200_sys_namespace_excludes_other_sys_namespaces() {
    let fixture = test_router_no_auth(function_name!()).await;
    assert_eq!(
        put(&fixture, TWO_SYS_USER, "/.sys-bootstrap/in-bootstrap").await,
        StatusCode::CREATED
    );
    assert_eq!(
        put(&fixture, TWO_SYS_USER, "/.sys-other/in-other").await,
        StatusCode::CREATED
    );

    assert_eq!(
        keys(&list(&fixture, TWO_SYS_USER, "/.sys-bootstrap/").await),
        vec!["in-bootstrap"]
    );
    assert_eq!(
        keys(&list(&fixture, TWO_SYS_USER, "/.sys-other/").await),
        vec!["in-other"]
    );
}

#[tokio::test]
#[traced_test]
async fn list_blobs_returns_401_namespace_not_granted() {
    let fixture = test_router_no_auth(function_name!()).await;

    for (auth, path) in [
        (MAIN_USER, "/.sys-bootstrap/"),
        (SYS_USER, "/"),
        (SYS_USER, "/.sys-other/"),
    ] {
        let res = fixture
            .client
            .get(path)
            .header("Authorization", auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
#[traced_test]
async fn list_blobs_returns_200_keys_by_prefix() {
    let fixture = test_router_no_auth(function_name!()).await;
    for key in [
        "backups/ant-archive-db/1",
        "backups/ant-archive-db/2",
        "backups/ant-archive-db-2/1",
        "other",
    ] {
        let path = format!("/.sys-bootstrap/{}", segment(key));
        assert_eq!(put(&fixture, SYS_USER, &path).await, StatusCode::CREATED);
    }

    let listing = list(
        &fixture,
        SYS_USER,
        "/.sys-bootstrap/?prefix=backups%2Fant-archive-db%2F",
    )
    .await;
    assert_eq!(
        keys(&listing),
        vec!["backups/ant-archive-db/1", "backups/ant-archive-db/2"]
    );
}

#[tokio::test]
#[traced_test]
async fn metrics_bytes_stored_counts_sys_namespaces_at_start() {
    let (mut fixture, auth) = test_router_auth(function_name!()).await;
    assert_eq!(put(&fixture, &auth, "/in-main").await, StatusCode::CREATED);
    assert_eq!(
        put(&fixture, SYS_USER, "/.sys-bootstrap/in-sys").await,
        StatusCode::CREATED
    );
    let expected: u64 = ["/in-main", "/.sys-bootstrap/in-sys"]
        .iter()
        .map(|p| fixture.make_outer_blob(p.as_bytes()).0.len() as u64 + 1)
        .sum();

    fixture.restart().await;

    let body = fixture.metrics.get("/metrics").send().await.text().await;
    assert!(
        body.contains(&format!("ant_archive_storage_bytes_stored {expected}")),
        "bytes gauge should be {expected}, both namespaces' blobs: {body}"
    );
}
