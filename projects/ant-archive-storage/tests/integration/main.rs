use ant_archive_storage_client::ListBlobsResponse;
use http::StatusCode;
use stdext::function_name;
use tracing_test::traced_test;

use crate::fixture::{test_router_auth, test_router_no_auth, TestFixture};

pub mod fixture;
mod namespaces;

#[tokio::test]
#[traced_test]
async fn put_blob_returns_401_missing_auth_header() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture.client.put("/some-key").send().await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn put_blob_returns_401_wrong_credentials() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture
        .client
        .put("/some-key")
        .header("Authorization", "Basic dXNlcjp3cm9uZy1wYXNzd29yZA==") // user:wrong-password
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn put_blob_returns_401_wrong_auth_scheme() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture
        .client
        .put("/some-key")
        .header("Authorization", "Bearer some-token")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn get_blob_returns_401_missing_auth_header() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture.client.get("/some-key").send().await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn get_blob_returns_401_wrong_credentials() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture
        .client
        .get("/some-key")
        .header("Authorization", "Basic dXNlcjp3cm9uZy1wYXNzd29yZA==")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn get_blob_returns_401_wrong_auth_scheme() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture
        .client
        .get("/some-key")
        .header("Authorization", "Bearer some-token")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn delete_blob_returns_401_missing_auth_header() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture.client.delete("/some-key").send().await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn delete_blob_returns_401_wrong_credentials() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture
        .client
        .delete("/some-key")
        .header("Authorization", "Basic dXNlcjp3cm9uZy1wYXNzd29yZA==")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn delete_blob_returns_401_wrong_auth_scheme() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture
        .client
        .delete("/some-key")
        .header("Authorization", "Bearer some-token")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn head_blob_returns_401_missing_auth_header() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture.client.head("/some-key").send().await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn head_blob_returns_401_wrong_credentials() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture
        .client
        .head("/some-key")
        .header("Authorization", "Basic dXNlcjp3cm9uZy1wYXNzd29yZA==")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn head_blob_returns_401_wrong_auth_scheme() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture
        .client
        .head("/some-key")
        .header("Authorization", "Bearer some-token")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn put_blob_returns_400_missing_tek_header() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let res = fixture
        .client
        .put("/some-key")
        .header("Authorization", &auth)
        .body(b"raw bytes without tek wrap".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[traced_test]
async fn put_blob_returns_201_success() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let (outer, tek) = fixture.make_outer_blob(b"hello world");
    let res = fixture
        .client
        .put("/my-key")
        .header("Authorization", &auth)
        .header("X-Ant-Tek", &tek)
        .body(outer)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);
}

/// A user granted only another namespace, like ant-backing-it-up's `.sys-bootstrap`, can't touch
/// ant-archive's blobs in `main`.
#[tokio::test]
#[traced_test]
async fn put_blob_returns_401_namespace_not_granted() {
    let fixture = test_router_no_auth(function_name!()).await;

    let (outer, tek) = fixture.make_outer_blob(b"hello world");
    let res = fixture
        .client
        .put("/my-key")
        .header("Authorization", "Basic c3lzLW9ubHk6c3lzLXBhc3N3b3Jk") // sys-only:sys-password
        .header("X-Ant-Tek", &tek)
        .body(outer)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn put_blob_returns_201_namespaces_include_main() {
    let fixture = test_router_no_auth(function_name!()).await;

    let (outer, tek) = fixture.make_outer_blob(b"hello world");
    let res = fixture
        .client
        .put("/my-key")
        .header("Authorization", "Basic Ym90aDpzeXMtcGFzc3dvcmQ=") // both:sys-password
        .header("X-Ant-Tek", &tek)
        .body(outer)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);
}

/// Each phase of a PUT is timed, so a node whose link or disk gets slower shows which.
#[tokio::test]
#[traced_test]
async fn put_blob_returns_201_times_each_phase() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let (outer, tek) = fixture.make_outer_blob(b"hello world");
    let res = fixture
        .client
        .put("/timed-key")
        .header("Authorization", &auth)
        .header("X-Ant-Tek", &tek)
        .body(outer)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);

    let body = fixture.metrics.get("/metrics").send().await.text().await;
    for phase in ["receive", "check", "copy", "fsync", "rename"] {
        assert!(
            body.contains(&format!(
                r#"ant_archive_storage_blob_put_phase_seconds_count{{phase="{phase}"}} 1"#
            )),
            "{phase} missing from metrics: {body}"
        );
    }
}

#[tokio::test]
#[traced_test]
async fn get_blob_returns_404_missing_key() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let res = fixture
        .client
        .get("/never-written")
        .header("Authorization", &auth)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
#[traced_test]
async fn get_blob_returns_200_round_trip() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let (outer, tek) = fixture.make_outer_blob(b"the quick brown fox");

    {
        let res = fixture
            .client
            .put("/round-trip-key")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer.clone())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    let bytes = {
        let res = fixture
            .client
            .get("/round-trip-key")
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        res.bytes().await
    };
    assert_eq!(bytes.as_ref(), outer.as_slice());
}

#[tokio::test]
#[traced_test]
async fn put_blob_uses_sharded_path_on_disk() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let key = "layout-test-key";
    let (outer, tek) = fixture.make_outer_blob(b"data");
    {
        let res = fixture
            .client
            .put(&format!("/{key}"))
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    let expected = ant_archive_storage::blob_path(&fixture.root, key);
    assert!(
        expected.exists(),
        "blob not at expected sharded path: {expected:?}"
    );

    // Verify two-level fan-out: blobs/<h[0..2]>/<h[2..4]>/<h>
    let components: Vec<_> = expected.components().collect();
    let n = components.len();
    let h2 = components[n - 3].as_os_str().to_str().unwrap();
    let h4 = components[n - 2].as_os_str().to_str().unwrap();
    let full = components[n - 1].as_os_str().to_str().unwrap();
    assert_eq!(h2.len(), 2, "first shard dir should be 2 hex chars");
    assert_eq!(h4.len(), 2, "second shard dir should be 2 hex chars");
    assert_eq!(&full[0..2], h2);
    assert_eq!(&full[2..4], h4);
}

#[tokio::test]
#[traced_test]
async fn put_blob_writes_encoding_v1_byte_on_disk() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let (outer, tek) = fixture.make_outer_blob(b"some bytes");
    {
        let res = fixture
            .client
            .put("/encoding-test")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer.clone())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    let path = ant_archive_storage::blob_path(&fixture.root, "encoding-test");
    let on_disk = std::fs::read(&path).expect("blob not found on disk");

    assert_eq!(on_disk[0], 1u8, "first byte must be encoding version 1");
    assert_eq!(
        &on_disk[1..],
        outer.as_slice(),
        "remainder must be outer blob"
    );
}

#[tokio::test]
#[traced_test]
async fn head_blob_returns_200_logical_size() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let (outer, tek) = fixture.make_outer_blob(b"exactly seventeen!!");
    {
        let res = fixture
            .client
            .put("/head-test")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer.clone())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    let content_length = {
        let res = fixture
            .client
            .head("/head-test")
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        res.headers()
            .get("content-length")
            .expect("Content-Length header missing")
            .to_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    assert_eq!(content_length, outer.len() as u64);
}

#[tokio::test]
#[traced_test]
async fn get_blob_returns_206_range_read() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let (outer, tek) = fixture.make_outer_blob(b"abcdefghij");
    {
        let res = fixture
            .client
            .put("/range-test")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer.clone())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    // Request bytes 2-5 (inclusive) of the stored outer blob.
    let bytes = {
        let res = fixture
            .client
            .get("/range-test")
            .header("Authorization", &auth)
            .header("Range", "bytes=2-5")
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
        res.bytes().await
    };
    assert_eq!(bytes.as_ref(), &outer[2..=5]);
}

#[tokio::test]
#[traced_test]
async fn get_blob_returns_206_open_ended_range() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let (outer, tek) = fixture.make_outer_blob(b"abcdefghij");
    {
        let res = fixture
            .client
            .put("/range-open-test")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer.clone())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    // bytes=5- means from offset 5 to end of the stored outer blob.
    let bytes = {
        let res = fixture
            .client
            .get("/range-open-test")
            .header("Authorization", &auth)
            .header("Range", "bytes=5-")
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
        res.bytes().await
    };
    assert_eq!(bytes.as_ref(), &outer[5..]);
}

#[tokio::test]
#[traced_test]
async fn delete_blob_returns_200_success() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let (outer, tek) = fixture.make_outer_blob(b"ephemeral");
    {
        let res = fixture
            .client
            .put("/delete-me")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .delete("/delete-me")
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }
}

#[tokio::test]
#[traced_test]
async fn delete_blob_returns_404_missing_key() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let res = fixture
        .client
        .delete("/nonexistent")
        .header("Authorization", &auth)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
#[traced_test]
async fn get_blob_returns_404_after_delete() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let (outer, tek) = fixture.make_outer_blob(b"bye");
    {
        let res = fixture
            .client
            .put("/transient")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .delete("/transient")
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    {
        let res = fixture
            .client
            .get("/transient")
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
#[traced_test]
async fn metrics_returns_200_with_prometheus_content() {
    let (fixture, _auth) = test_router_auth(function_name!()).await;
    let metrics = &fixture.metrics;

    let body = {
        let res = metrics.get("/metrics").send().await;
        assert_eq!(res.status(), StatusCode::OK);
        res.text().await
    };
    assert!(
        body.contains("ant_archive_storage_bytes_stored"),
        "metrics body should contain bytes gauge: {body}"
    );
}

#[tokio::test]
#[traced_test]
async fn metrics_increments_counter_on_put_and_get() {
    let (fixture, auth) = test_router_auth(function_name!()).await;
    let metrics = &fixture.metrics;

    let (outer, tek) = fixture.make_outer_blob(b"data");
    {
        let res = fixture
            .client
            .put("/counter-test")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .get("/counter-test")
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    let body = {
        let res = metrics.get("/metrics").send().await;
        assert_eq!(res.status(), StatusCode::OK);
        res.text().await
    };
    assert!(
        body.contains(r#"ant_archive_storage_http_requests_total{method="PUT",route="/{storage_key}",status="201"} 1"#),
        "PUT missing from metrics: {body}"
    );
    assert!(
        body.contains(r#"ant_archive_storage_http_requests_total{method="GET",route="/{storage_key}",status="200"} 1"#),
        "GET missing from metrics: {body}"
    );
}

#[tokio::test]
#[traced_test]
async fn metrics_records_request_duration_histogram() {
    let (fixture, auth) = test_router_auth(function_name!()).await;
    let metrics = &fixture.metrics;

    let (outer, tek) = fixture.make_outer_blob(b"data");
    {
        let res = fixture
            .client
            .put("/histogram-test")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    let body = {
        let res = metrics.get("/metrics").send().await;
        assert_eq!(res.status(), StatusCode::OK);
        res.text().await
    };
    assert!(
        body.contains(r#"ant_archive_storage_http_request_duration_seconds_count{method="PUT",route="/{storage_key}",status="201"} 1"#),
        "duration histogram missing from metrics: {body}"
    );
}

#[tokio::test]
#[traced_test]
async fn metrics_bytes_stored_increases_on_put() {
    let (fixture, auth) = test_router_auth(function_name!()).await;
    let metrics = &fixture.metrics;

    let (outer, tek) = fixture.make_outer_blob(b"hello");
    let expected_bytes = on_disk_size(&outer);
    {
        let res = fixture
            .client
            .put("/bytes-test")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    let body = {
        let res = metrics.get("/metrics").send().await;
        assert_eq!(res.status(), StatusCode::OK);
        res.text().await
    };
    assert!(
        body.contains(&format!(
            "ant_archive_storage_bytes_stored {expected_bytes}"
        )),
        "bytes gauge should be {expected_bytes} after storing outer blob: {body}"
    );
}

#[tokio::test]
#[traced_test]
async fn metrics_bytes_stored_decreases_on_delete() {
    let (fixture, auth) = test_router_auth(function_name!()).await;
    let metrics = &fixture.metrics;

    let (outer, tek) = fixture.make_outer_blob(b"hello");
    {
        let res = fixture
            .client
            .put("/bytes-delete-test")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .delete("/bytes-delete-test")
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    let body = {
        let res = metrics.get("/metrics").send().await;
        assert_eq!(res.status(), StatusCode::OK);
        res.text().await
    };
    assert!(
        body.contains("ant_archive_storage_bytes_stored 0"),
        "bytes gauge should be 0 after delete: {body}"
    );
}

#[tokio::test]
#[traced_test]
async fn metrics_bytes_stored_counts_blobs_on_disk_at_start() {
    let (mut fixture, auth) = test_router_auth(function_name!()).await;

    let (outer, tek) = fixture.make_outer_blob(b"hello");
    let expected_bytes = on_disk_size(&outer);
    {
        let res = fixture
            .client
            .put("/restart-test")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    fixture.restart().await;
    let body = fixture.metrics.get("/metrics").send().await.text().await;
    assert!(
        body.contains(&format!(
            "ant_archive_storage_bytes_stored {expected_bytes}"
        )),
        "bytes gauge should be {expected_bytes}, the blob stored before the start: {body}"
    );

    {
        let res = fixture
            .client
            .delete("/restart-test")
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }
    let body = fixture.metrics.get("/metrics").send().await.text().await;
    assert!(
        body.contains("ant_archive_storage_bytes_stored 0"),
        "bytes gauge should be 0 after deleting the blob stored before the start: {body}"
    );
}

#[tokio::test]
#[traced_test]
async fn metrics_bytes_stored_adjusts_on_overwrite() {
    let (fixture, auth) = test_router_auth(function_name!()).await;
    let metrics = &fixture.metrics;

    let (outer, tek) = fixture.make_outer_blob(b"hello");
    {
        let res = fixture
            .client
            .put("/overwrite-test")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    let (outer, tek) = fixture.make_outer_blob(b"goodbye world");
    let expected_bytes = on_disk_size(&outer);
    {
        let res = fixture
            .client
            .put("/overwrite-test")
            .header("Authorization", &auth)
            .header("X-Ant-Tek", &tek)
            .body(outer)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    let body = {
        let res = metrics.get("/metrics").send().await;
        assert_eq!(res.status(), StatusCode::OK);
        res.text().await
    };
    assert!(
        body.contains(&format!(
            "ant_archive_storage_bytes_stored {expected_bytes}"
        )),
        "bytes gauge should be {expected_bytes} after overwrite: {body}"
    );
}

/// A blob's size on disk: its version byte, then the outer blob.
fn on_disk_size(outer: &[u8]) -> u64 {
    outer.len() as u64 + 1
}

/// Garbage in place of the blob's bytes, its length kept, like a disk that fails its checksums:
/// not even the version byte reads.
fn corrupt(fixture: &TestFixture, storage_key: &str) {
    let path = ant_archive_storage::blob_path(&fixture.root, storage_key);
    let len = std::fs::metadata(&path).unwrap().len() as usize;
    std::fs::write(&path, vec![0xff; len]).unwrap();
}

fn key_hash(storage_key: &str) -> String {
    use sha2::{Digest, Sha256};
    base16ct::lower::encode_string(&Sha256::digest(storage_key.as_bytes()))
}

async fn put_blobs(fixture: &TestFixture, auth: &str, keys: &[&str]) {
    for key in keys {
        let (outer, tek) = fixture.make_outer_blob(key.as_bytes());
        let res = fixture
            .client
            .put(&format!("/{key}"))
            .header("Authorization", auth)
            .header("X-Ant-Tek", &tek)
            .body(outer)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }
}

#[tokio::test]
#[traced_test]
async fn list_blobs_returns_401_missing_auth_header() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture.client.get("/").send().await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn list_blobs_returns_200_empty() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let res = fixture
        .client
        .get("/")
        .header("Authorization", &auth)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let body: ListBlobsResponse = res.json().await;
    assert!(body.blobs.is_empty());
    assert_eq!(body.next, None);
}

#[tokio::test]
#[traced_test]
async fn list_blobs_returns_200_hashes_in_order() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let keys = ["list-a", "list-b", "list-c"];
    put_blobs(&fixture, &auth, &keys).await;

    let res = fixture
        .client
        .get("/")
        .header("Authorization", &auth)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let body: ListBlobsResponse = res.json().await;

    let mut expected: Vec<String> = keys.iter().map(|k| key_hash(k)).collect();
    expected.sort();
    assert_eq!(
        body.blobs
            .iter()
            .map(|b| b.hash.clone())
            .collect::<Vec<_>>(),
        expected
    );
    assert_eq!(body.next, None);

    for blob in &body.blobs {
        let key = keys.iter().find(|k| key_hash(k) == blob.hash).unwrap();
        let (outer, _) = fixture.make_outer_blob(key.as_bytes());
        assert_eq!(blob.size, on_disk_size(&outer), "size of {key}");
    }
}

#[tokio::test]
#[traced_test]
async fn list_blobs_returns_200_paginated() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let keys = ["page-1", "page-2", "page-3", "page-4", "page-5"];
    put_blobs(&fixture, &auth, &keys).await;

    let mut seen: Vec<String> = vec![];
    let mut after: Option<String> = None;
    loop {
        let url = match &after {
            Some(after) => format!("/?limit=2&after={after}"),
            None => "/?limit=2".to_string(),
        };
        let res = fixture
            .client
            .get(&url)
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);

        let body: ListBlobsResponse = res.json().await;
        assert!(body.blobs.len() <= 2);
        seen.extend(body.blobs.into_iter().map(|b| b.hash));

        match body.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }

    let mut expected: Vec<String> = keys.iter().map(|k| key_hash(k)).collect();
    expected.sort();
    assert_eq!(seen, expected);
}

#[tokio::test]
#[traced_test]
async fn list_blobs_returns_400_malformed_query() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    for query in [
        "after=..%2F..%2Fetc",
        "after=ABCDEF",
        "limit=0",
        "limit=100001",
    ] {
        let res = fixture
            .client
            .get(&format!("/?{query}"))
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "query {query}");
    }
}

#[tokio::test]
#[traced_test]
async fn list_blobs_returns_200_ignores_temporary_files() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    put_blobs(&fixture, &auth, &["real-blob"]).await;

    // A PUT interrupted before its rename leaves a file in the tmp dir.
    std::fs::create_dir_all(fixture.root.join("_tmpdir")).unwrap();
    std::fs::write(fixture.root.join("_tmpdir").join(".tmpAbC123"), b"partial").unwrap();

    let res = fixture
        .client
        .get("/")
        .header("Authorization", &auth)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let body: ListBlobsResponse = res.json().await;
    assert_eq!(
        body.blobs
            .iter()
            .map(|b| b.hash.clone())
            .collect::<Vec<_>>(),
        vec![key_hash("real-blob")]
    );
}

#[tokio::test]
#[traced_test]
async fn delete_blob_by_hash_returns_401_missing_auth_header() {
    let fixture = test_router_no_auth(function_name!()).await;

    let res = fixture
        .client
        .delete(&format!("/blobs/{}", key_hash("some-key")))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn delete_blob_by_hash_returns_200_success() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    put_blobs(&fixture, &auth, &["orphan", "survivor"]).await;

    {
        let res = fixture
            .client
            .delete(&format!("/blobs/{}", key_hash("orphan")))
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    {
        let res = fixture
            .client
            .get("/orphan")
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    let res = fixture
        .client
        .get("/")
        .header("Authorization", &auth)
        .send()
        .await;
    let body: ListBlobsResponse = res.json().await;
    assert_eq!(
        body.blobs
            .iter()
            .map(|b| b.hash.clone())
            .collect::<Vec<_>>(),
        vec![key_hash("survivor")]
    );
}

#[tokio::test]
#[traced_test]
async fn delete_blob_by_hash_returns_404_missing_hash() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    let res = fixture
        .client
        .delete(&format!("/blobs/{}", key_hash("never-written")))
        .header("Authorization", &auth)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
#[traced_test]
async fn delete_blob_by_hash_returns_400_malformed_hash() {
    let (fixture, auth) = test_router_auth(function_name!()).await;

    for hash in [
        "..%2F..%2Fsecret".to_string(),
        "abc".to_string(),
        key_hash("upper").to_uppercase(),
        format!("{}0", key_hash("too-long")),
    ] {
        let res = fixture
            .client
            .delete(&format!("/blobs/{hash}"))
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "hash {hash}");
    }
}

#[tokio::test]
#[traced_test]
async fn metrics_bytes_stored_decreases_on_delete_by_hash() {
    let (fixture, auth) = test_router_auth(function_name!()).await;
    let metrics = &fixture.metrics;

    put_blobs(&fixture, &auth, &["counted"]).await;

    {
        let res = fixture
            .client
            .delete(&format!("/blobs/{}", key_hash("counted")))
            .header("Authorization", &auth)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    let body = {
        let res = metrics.get("/metrics").send().await;
        assert_eq!(res.status(), StatusCode::OK);
        res.text().await
    };
    assert!(
        body.contains("ant_archive_storage_bytes_stored 0"),
        "bytes gauge should be 0 after delete: {body}"
    );
}

/// Deleting needs only the file's name, a blob whose bytes don't read is deleted like any other.
#[tokio::test]
#[traced_test]
async fn delete_blob_returns_200_unreadable_blob() {
    let (fixture, auth) = test_router_auth(function_name!()).await;
    put_blobs(&fixture, &auth, &["unreadable"]).await;
    corrupt(&fixture, "unreadable");

    let res = fixture
        .client
        .delete("/unreadable")
        .header("Authorization", &auth)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert!(!ant_archive_storage::blob_path(&fixture.root, "unreadable").exists());
}

#[tokio::test]
#[traced_test]
async fn delete_blob_by_hash_returns_200_unreadable_blob() {
    let (fixture, auth) = test_router_auth(function_name!()).await;
    put_blobs(&fixture, &auth, &["unreadable"]).await;
    corrupt(&fixture, "unreadable");

    let res = fixture
        .client
        .delete(&format!("/blobs/{}", key_hash("unreadable")))
        .header("Authorization", &auth)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert!(!ant_archive_storage::blob_path(&fixture.root, "unreadable").exists());
}

/// One blob that doesn't read can't hide the others from ant-archive's orphan sweep.
#[tokio::test]
#[traced_test]
async fn list_blobs_returns_200_unreadable_blob() {
    let (fixture, auth) = test_router_auth(function_name!()).await;
    let keys = ["unreadable", "readable"];
    put_blobs(&fixture, &auth, &keys).await;
    corrupt(&fixture, "unreadable");

    let res = fixture
        .client
        .get("/")
        .header("Authorization", &auth)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let body: ListBlobsResponse = res.json().await;
    let mut expected: Vec<String> = keys.iter().map(|k| key_hash(k)).collect();
    expected.sort();
    assert_eq!(
        body.blobs
            .iter()
            .map(|b| b.hash.clone())
            .collect::<Vec<_>>(),
        expected
    );
}
