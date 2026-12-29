use std::collections::{HashMap, HashSet};

use ant_archive_client::{MAX_OBJECT_BYTES, metadata::ListObjectsResponse, vacuum::VacuumReport};
use http::StatusCode;
use stdext::function_name;
use tracing_test::traced_test;

use ant_library::sd::writer::ServiceDiscoveryWriter;

use crate::fixture::{Fixture, TEST_BEARER_TOKEN};

pub mod fixture;
mod metadata;

#[tokio::test]
#[traced_test]
async fn put_object_returns_401_missing_bearer_token() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    let res = fixture
        .client
        .put(&format!("/o/{}/my-key", ids.private_id))
        .body(b"data".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn put_object_returns_401_invalid_bearer_token() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    let res = fixture
        .client
        .put(&format!("/o/{}/my-key", ids.private_id))
        .header("Authorization", "Bearer wrong-token")
        .body(b"data".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn put_object_returns_404_bucket_not_found() {
    let fixture = Fixture::new(function_name!()).await;

    let res = fixture
        .client
        .put("/o/b-nonexistent/my-key")
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .body(b"data".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
#[traced_test]
async fn put_object_returns_201_success() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    let res = fixture
        .client
        .put(&format!("/o/{}/my-key", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .body(b"hello world".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);
}

/// With a replication factor of 1, like dev's one storage node, each chunk is one shard on one
/// node, which reads back.
#[tokio::test]
#[traced_test]
async fn put_object_returns_201_replication_factor_1() {
    let fixture = Fixture::new_with_replication_factor(function_name!(), 1).await;
    let ids = fixture.bucket_ids().await;

    let res = fixture
        .client
        .put(&format!("/o/{}/my-key", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .body(b"hello world, one copy".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);

    // 21 bytes in 10-byte chunks: 3 chunks, each one shard placed once.
    assert_eq!(fixture.count("select count(*) from archive_shard").await, 3);
    assert_eq!(
        fixture
            .count("select count(*) from archive_placement")
            .await,
        3
    );

    let res = fixture
        .client
        .get(&format!("/o/{}/my-key", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.bytes().await.as_ref(), b"hello world, one copy");
}

/// A chunk's shards go to their nodes at once: the chunk takes as long as its slowest node, not
/// every node's time added up.
#[tokio::test]
#[traced_test]
async fn put_object_returns_201_writes_a_chunks_shards_in_parallel() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    fixture.slow_storage_nodes(std::time::Duration::from_millis(500));

    let started = std::time::Instant::now();
    let res = fixture
        .client
        .put(&format!("/o/{}/one-chunk", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        // One 10 byte chunk, its 3 shards on the 3 nodes.
        .body(b"0123456789".as_slice())
        .send()
        .await;
    let took = started.elapsed();

    assert_eq!(res.status(), StatusCode::CREATED);
    assert!(
        took < std::time::Duration::from_millis(1200),
        "3 shards at 500ms each took {took:?}, one after another"
    );
}

/// Each storage node's shard PUTs are timed and their bytes counted, so a node that gets slower
/// than the others shows on its own.
#[tokio::test]
#[traced_test]
async fn put_object_returns_201_times_each_nodes_shard_puts() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    // Two 10 byte chunks, each with a shard on each of the 3 nodes.
    put_object(&fixture, &ids.private_id, "timed", b"two chunks of data").await;

    for node in ["sn1", "sn2", "sn3"] {
        let labels = format!(r#"{{node="{node}"}}"#);
        assert_eq!(
            metric(
                &fixture,
                &format!("ant_archive_shard_put_seconds_count{labels}")
            )
            .await,
            Some(2.0),
            "{node}"
        );
        assert!(
            metric(
                &fixture,
                &format!("ant_archive_shard_put_bytes_total{labels}")
            )
            .await
            .is_some_and(|bytes| bytes > 20.0),
            "{node}"
        );
    }
}

#[tokio::test]
#[traced_test]
async fn put_object_returns_201_nested_key() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    let res = fixture
        .client
        .put(&format!("/o/{}/schemas/anthill.toml", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .body(b"schema content".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);
}

#[tokio::test]
#[traced_test]
async fn get_object_returns_404_missing_key() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    let res = fixture
        .client
        .get(&format!("/o/{}/never-written", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
#[traced_test]
async fn get_object_returns_200_round_trip() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    let payload = b"the quick brown fox";

    {
        let res = fixture
            .client
            .put(&format!("/o/{}/round-trip", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(payload.as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .get(&format!("/o/{}/round-trip", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.bytes().await.as_ref(), payload);
    }
}

#[tokio::test]
#[traced_test]
async fn get_object_returns_200_nested_key_round_trip() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    let payload = b"nested object";

    {
        let res = fixture
            .client
            .put(&format!("/o/{}/a/b/c/file.bin", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(payload.as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .get(&format!("/o/{}/a/b/c/file.bin", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.bytes().await.as_ref(), payload);
    }
}

#[tokio::test]
#[traced_test]
async fn get_object_returns_200_public_bucket_no_auth() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    let payload = b"public data";

    {
        let res = fixture
            .client
            .put(&format!("/o/{}/pub-key", ids.public_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(payload.as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .get(&format!("/o/{}/pub-key", ids.public_id))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.bytes().await.as_ref(), payload);
    }
}

#[tokio::test]
#[traced_test]
async fn get_object_returns_200_internal_bucket_with_valid_token() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    let payload = b"internal data";

    {
        let res = fixture
            .client
            .put(&format!("/o/{}/int-key", ids.internal_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(payload.as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .get(&format!("/o/{}/int-key", ids.internal_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }
}

#[tokio::test]
#[traced_test]
async fn get_object_returns_404_internal_bucket_no_auth() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    {
        let res = fixture
            .client
            .put(&format!("/o/{}/int-key", ids.internal_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(b"data".as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .get(&format!("/o/{}/int-key", ids.internal_id))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
#[traced_test]
async fn get_object_returns_404_private_bucket_no_auth() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    {
        let res = fixture
            .client
            .put(&format!("/o/{}/priv-key", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(b"data".as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    // Unauthenticated requests against private buckets return 404 to prevent bucket enumeration.
    {
        let res = fixture
            .client
            .get(&format!("/o/{}/priv-key", ids.private_id))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
#[traced_test]
async fn delete_object_returns_200_success() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    {
        let res = fixture
            .client
            .put(&format!("/o/{}/to-delete", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(b"ephemeral".as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .delete(&format!("/o/{}/to-delete", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }
}

#[tokio::test]
#[traced_test]
async fn delete_object_returns_404_missing_key() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    let res = fixture
        .client
        .delete(&format!("/o/{}/nonexistent", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
#[traced_test]
async fn get_object_returns_404_after_delete() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    {
        let res = fixture
            .client
            .put(&format!("/o/{}/transient", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(b"bye".as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .delete(&format!("/o/{}/transient", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    {
        let res = fixture
            .client
            .get(&format!("/o/{}/transient", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
#[traced_test]
async fn put_object_returns_201_overwrites_existing() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    let original = b"original content";
    let updated = b"updated content";

    {
        let res = fixture
            .client
            .put(&format!("/o/{}/overwrite-key", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(original.as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .put(&format!("/o/{}/overwrite-key", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(updated.as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .get(&format!("/o/{}/overwrite-key", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.bytes().await.as_ref(), updated);
    }
}

#[tokio::test]
#[traced_test]
async fn put_object_returns_507_when_no_nodes_have_capacity() {
    let fixture = Fixture::new_with_capacity(function_name!(), 0).await;
    let ids = fixture.bucket_ids().await;

    let res = fixture
        .client
        .put(&format!("/o/{}/any-key", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .body(b"hello".as_slice())
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::INSUFFICIENT_STORAGE);
}

#[tokio::test]
#[traced_test]
async fn put_object_capacity_check_uses_consistent_size_units() {
    // Each 50-byte object is five 10-byte chunks of 10 + 16 (AES-GCM tag) shard bytes, so
    // the capacity holds exactly two.
    let fixture = Fixture::new_with_capacity(function_name!(), 2 * 5 * (10 + 16)).await;
    let ids = fixture.bucket_ids().await;

    let res1 = fixture
        .client
        .put(&format!("/o/{}/obj-a", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .body(b"12345678901234567890123456789012345678901234567890".as_slice())
        .send()
        .await;
    assert_eq!(res1.status(), StatusCode::CREATED);

    let res2 = fixture
        .client
        .put(&format!("/o/{}/obj-b", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .body(b"12345678901234567890123456789012345678901234567890".as_slice())
        .send()
        .await;
    assert_eq!(res2.status(), StatusCode::CREATED);

    let get_res = fixture
        .client
        .get(&format!("/o/{}/obj-b", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(get_res.status(), StatusCode::OK);
}

#[tokio::test]
#[traced_test]
async fn put_object_returns_507_deleted_object_not_yet_vacuumed() {
    // Each 40-byte object is four chunks of 10 + 16 shard bytes: room for one, not two.
    let fixture = Fixture::new_with_capacity(function_name!(), 2 * 4 * (10 + 16) - 1).await;
    let ids = fixture.bucket_ids().await;

    put_object(
        &fixture,
        &ids.private_id,
        "obj-to-delete",
        "x".repeat(40).as_bytes(),
    )
    .await;
    delete_object(&fixture, &ids.private_id, "obj-to-delete").await;

    // Deleting only marks the object deletable, so its shards still fill the nodes.
    {
        let res = fixture
            .client
            .put(&format!("/o/{}/new-obj", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body("y".repeat(40))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::INSUFFICIENT_STORAGE);
    }

    vacuum(&fixture).await;

    put_object(
        &fixture,
        &ids.private_id,
        "new-obj",
        "y".repeat(40).as_bytes(),
    )
    .await;

    let get_res = fixture
        .client
        .get(&format!("/o/{}/new-obj", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(get_res.status(), StatusCode::OK);
    assert_eq!(get_res.text().await, "y".repeat(40));
}

/// An upload holds room on its nodes for all of its shards from when it's placed, not as each
/// lands: another upload, on any instance, isn't placed in room the first still needs.
#[tokio::test]
#[traced_test]
async fn put_object_returns_507_room_held_by_an_upload_in_progress() {
    // Each 40-byte object is four chunks of 10 + 16 shard bytes: room for one, not two.
    let fixture = Fixture::new_with_capacity(function_name!(), 2 * 4 * (10 + 16) - 1).await;
    let ids = fixture.bucket_ids().await;

    let (send, body) = futures::channel::mpsc::unbounded::<Result<bytes::Bytes, std::io::Error>>();
    let first = tokio::spawn(
        fixture
            .client
            .put(&format!("/o/{}/first", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .header("Content-Length", "40")
            .body(reqwest::Body::wrap_stream(body))
            .send(),
    );

    // Its first chunk lands on all three nodes, and the rest is still to come. The chunker reads
    // a chunk ahead, to know which is the last, so the second chunk's bytes go too.
    send.unbounded_send(Ok("x".repeat(20).into())).unwrap();
    for _ in 0..100 {
        if fixture.count("select count(*) from archive_placement").await == 3 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(
        fixture.count("select count(*) from archive_placement").await,
        3
    );

    let second = fixture
        .new_instance("other-instance")
        .await
        .put(&format!("/o/{}/second", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .body("y".repeat(40))
        .send()
        .await;
    assert_eq!(second.status(), StatusCode::INSUFFICIENT_STORAGE);

    send.unbounded_send(Ok("x".repeat(20).into())).unwrap();
    drop(send);
    assert_eq!(first.await.unwrap().status(), StatusCode::CREATED);
}

/// Uploads racing to create the same key all land, as if one had overwritten the other.
#[tokio::test]
#[traced_test]
async fn put_object_returns_201_concurrent_first_puts_to_a_new_key() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    let other = fixture.new_instance("other-instance").await;

    for round in 0..10 {
        let path = format!("/o/{}/new-{round}", ids.private_id);
        let put = |client: &ant_library_test::axum_test_client::TestClient, body: &'static str| {
            client
                .put(&path)
                .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
                .body(body)
                .send()
        };
        let (a, b) = tokio::join!(put(&fixture.client, "from a"), put(&other, "from b"));

        assert_eq!(
            (a.status(), b.status()),
            (StatusCode::CREATED, StatusCode::CREATED),
            "round {round}"
        );
    }
}

#[tokio::test]
#[traced_test]
async fn delete_object_returns_200_even_when_storage_node_unreachable() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    let res = fixture
        .client
        .put(&format!("/o/{}/to-leak", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .body(b"sensitive data".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);

    // Remote the service from discovery
    {
        let endpoints = fixture.sd.resolve_all("ant-archive-storage").await;
        fixture.sd.stop_refreshing("ant-archive-storage").await;

        for e in endpoints {
            ServiceDiscoveryWriter::new(fixture.consul_port)
                .deregister_remote_service(&e.node, "ant-archive-storage")
                .await
                .unwrap();
        }
    }

    let del = fixture
        .client
        .delete(&format!("/o/{}/to-leak", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;

    assert_eq!(del.status(), StatusCode::OK);
}

#[tokio::test]
#[traced_test]
async fn get_object_returns_200_with_replica_failover() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    let payload = b"failover";

    let res = fixture
        .client
        .put(&format!("/o/{}/failover-key", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .body(payload.as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);

    let obj = fixture
        .db
        .get_current_object(&ids.private_id, "failover-key")
        .await
        .unwrap()
        .unwrap();
    let chunks = fixture
        .db
        .list_chunks_for_object(&obj.object_id)
        .await
        .unwrap();
    let chunk = chunks.first().unwrap();

    // Retrieve the real storage key and checksum written by the PUT.
    let placements = fixture
        .db
        .list_chunk_shard_placements(&chunk.chunk_id)
        .await
        .unwrap();

    {
        // Corrupt a placement's checksum, it should fallback to other nodes
        fixture
            .db
            .upsert_shard_placement(
                &chunk.chunk_id,
                placements[0].shard_idx,
                &placements[0].storage_node_id,
                &placements[0].storage_key,
                payload.len() as i64,
                "BAD-CHECKSUM".as_bytes(),
            )
            .await
            .unwrap();
    }

    let res = fixture
        .client
        .get(&format!("/o/{}/failover-key", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.bytes().await.as_ref(), payload);
}

#[tokio::test]
#[traced_test]
async fn put_object_returns_200_and_places_on_requested_node() {
    // It still chooses forced to choose that one if the header is supplied
    let mut map = HashMap::new();
    map.insert("sn-test1".to_string(), 0);
    map.insert("sn-test2".to_string(), 100);
    map.insert("sn-test3".to_string(), 100);
    let fixture = Fixture::new_with_capacities(function_name!(), map).await;
    let ids = fixture.bucket_ids().await;

    let res = fixture
        .client
        .put(&format!("/o/{}/pinned-key", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .header("X-Ant-Capability-Can-Select-Storage-Node", "sn-test1")
        .body(b"data".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED, "{}", res.text().await);

    let obj = fixture
        .db
        .get_current_object(&ids.private_id, "pinned-key")
        .await
        .unwrap()
        .unwrap();

    let chunks = fixture
        .db
        .list_chunks_for_object(&obj.object_id)
        .await
        .unwrap();
    let chunk = chunks.first().unwrap();

    let placements = fixture
        .db
        .list_chunk_shard_placements(&chunk.chunk_id)
        .await
        .unwrap();

    assert!(placements.iter().any(|p| p.storage_node_id == "sn-test1"));
}

/// ant-archive serves its database pool's checkouts like ant-on-the-web does, so a request's
/// queries show on the same panels.
#[tokio::test]
#[traced_test]
async fn metrics_returns_200_db_pool_checkouts() {
    let fixture = Fixture::new(function_name!()).await;
    fixture.bucket_ids().await;

    let checkouts = metric(
        &fixture,
        "ant_archive_db_pool_checkouts_total{wait=\"immediate\"}",
    )
    .await;
    assert!(checkouts.is_some_and(|c| c > 0.0), "{checkouts:?}");
}

/// The nodes each of the object's chunks has a shard on.
/// The value of the series named exactly `series`, with its labels, in ant-archive's metrics.
async fn metric(fixture: &Fixture, series: &str) -> Option<f64> {
    let body = fixture.metrics.get("/metrics").send().await.text().await;
    body.lines()
        .find_map(|line| line.strip_prefix(series)?.strip_prefix(' '))
        .map(|value| value.parse().unwrap())
}

async fn nodes_per_chunk(fixture: &Fixture, bucket_id: &str, key: &str) -> Vec<HashSet<String>> {
    let obj = fixture
        .db
        .get_current_object(bucket_id, key)
        .await
        .unwrap()
        .unwrap();
    let mut nodes = vec![];
    for chunk in fixture
        .db
        .list_chunks_for_object(&obj.object_id)
        .await
        .unwrap()
    {
        let placements = fixture
            .db
            .list_chunk_shard_placements(&chunk.chunk_id)
            .await
            .unwrap();
        nodes.push(placements.into_iter().map(|p| p.storage_node_id).collect());
    }
    nodes
}

/// A shard whose node fails goes to a node with none of the object's shards, so every chunk
/// stays on 3 distinct nodes.
#[tokio::test]
#[traced_test]
async fn put_object_returns_201_replaces_a_failed_node_with_another() {
    let mut map = HashMap::new();
    for node in ["sn-test1", "sn-test2", "sn-test3", "sn-test4"] {
        map.insert(node.to_string(), 1024 * 1024);
    }
    let fixture = Fixture::new_with_capacities(function_name!(), map).await;
    let ids = fixture.bucket_ids().await;
    fixture.stop_storage_node("sn-test1");

    let res = fixture
        .client
        .put(&format!("/o/{}/replaced", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        // Placed on the stopped node, so a shard needs a replacement.
        .header("X-Ant-Capability-Can-Select-Storage-Node", "sn-test1")
        .body(b"two chunks of data".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED, "{}", res.text().await);

    let expected: HashSet<String> = ["sn-test2", "sn-test3", "sn-test4"]
        .iter()
        .map(|n| n.to_string())
        .collect();
    for nodes in nodes_per_chunk(&fixture, &ids.private_id, "replaced").await {
        assert_eq!(nodes, expected);
    }
}

/// A node's failed shard PUTs count against it, and its failures don't count as PUT times.
#[tokio::test]
#[traced_test]
async fn put_object_returns_201_counts_a_failed_nodes_shard_puts() {
    let mut map = HashMap::new();
    for node in ["sn-test1", "sn-test2", "sn-test3", "sn-test4"] {
        map.insert(node.to_string(), 1024 * 1024);
    }
    let fixture = Fixture::new_with_capacities(function_name!(), map).await;
    let ids = fixture.bucket_ids().await;
    fixture.stop_storage_node("sn-test1");

    let res = fixture
        .client
        .put(&format!("/o/{}/failed", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        // Placed on the stopped node, so its shards fail there first.
        .header("X-Ant-Capability-Can-Select-Storage-Node", "sn-test1")
        .body(b"two chunks of data".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED, "{}", res.text().await);

    assert!(
        metric(
            &fixture,
            r#"ant_archive_shard_put_failures_total{node="sn1"}"#
        )
        .await
        .is_some_and(|failures| failures >= 1.0)
    );
    assert_eq!(
        metric(
            &fixture,
            r#"ant_archive_shard_put_seconds_count{node="sn1"}"#
        )
        .await,
        None
    );
    assert_eq!(
        metric(
            &fixture,
            r#"ant_archive_shard_put_failures_total{node="sn2"}"#
        )
        .await,
        None
    );
}

/// A node chosen to replace a failed one counts as holding a shard: a second failure can't be
/// replaced by it too. With one healthy node there's nowhere for 3 distinct shards, so the PUT
/// fails rather than put a chunk's shards on one node, which looks like 3 copies but is 1.
///
/// Which 3 of the 4 nodes an object starts on depends on its random id, and only some starts need
/// two replacements, so the test PUTs several objects.
#[tokio::test]
#[traced_test]
async fn put_object_returns_507_one_healthy_node_for_three_shards() {
    let mut map = HashMap::new();
    for node in ["sn-test1", "sn-test2", "sn-test3", "sn-test4"] {
        map.insert(node.to_string(), 1024 * 1024);
    }
    let fixture = Fixture::new_with_capacities(function_name!(), map).await;
    let ids = fixture.bucket_ids().await;
    for node in ["sn-test1", "sn-test2", "sn-test3"] {
        fixture.stop_storage_node(node);
    }

    for i in 0..12 {
        let res = fixture
            .client
            .put(&format!("/o/{}/unreplaceable-{i}", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            // Starts on a stopped node, with two of 3 more to choose from.
            .header("X-Ant-Capability-Can-Select-Storage-Node", "sn-test1")
            .body(b"data".as_slice())
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::INSUFFICIENT_STORAGE, "object {i}");
    }
}

#[tokio::test]
#[traced_test]
async fn put_object_returns_400_if_no_such_requested_node() {
    // It still chooses forced to choose that one if the header is supplied
    let fixture = Fixture::new_with_capacity(function_name!(), 0).await;
    let ids = fixture.bucket_ids().await;

    let res = fixture
        .client
        .put(&format!("/o/{}/pinned-key", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .header("X-Ant-Capability-Can-Select-Storage-Node", "blah-blah")
        .body(b"data".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[traced_test]
async fn list_buckets_returns_401_missing_bearer_token() {
    let fixture = Fixture::new(function_name!()).await;

    let res = fixture.client.get("/buckets").send().await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn list_buckets_returns_200_with_client_buckets() {
    let fixture = Fixture::new(function_name!()).await;

    let ids = fixture.bucket_ids().await;
    assert!(!ids.private_id.is_empty());
    assert!(!ids.internal_id.is_empty());
    assert!(!ids.public_id.is_empty());
    assert_ne!(ids.private_id, ids.internal_id);
    assert_ne!(ids.private_id, ids.public_id);
    assert_ne!(ids.internal_id, ids.public_id);
}

#[tokio::test]
#[traced_test]
async fn list_objects_returns_404_with_no_auth() {
    let fixture = Fixture::new(function_name!()).await;

    {
        let res = fixture
            .client
            .get(&format!(
                "/m/objects/{}/prefix1",
                fixture.bucket_ids().await.internal_id
            ))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    {
        let res = fixture
            .client
            .get(&format!(
                "/m/objects/{}/prefix2",
                fixture.bucket_ids().await.private_id
            ))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
#[traced_test]
async fn list_objects_returns_200_with_objects() {
    let fixture = Fixture::new(function_name!()).await;

    let ids = fixture.bucket_ids().await;

    {
        let res = fixture
            .client
            .put(&format!("/o/{}/prefix1", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(b"sensitive data 1".as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .put(&format!(
                "/o/{}/prefix2-and/then.some/stuff-afterwards",
                ids.private_id
            ))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(b"sensitive data 2".as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }
    {
        let res = fixture
            .client
            .put(&format!(
                "/o/{}/prebad-and/then.some/stuff-afterwards",
                ids.private_id
            ))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(b"sensitive data 3".as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    {
        let res = fixture
            .client
            .get(&format!("/m/objects/{}/pref", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let mut body: ListObjectsResponse = res.json().await;

        assert_eq!(body.objects.len(), 2);
        body.objects.sort_by(|a, b| a.key.cmp(&b.key));

        assert_eq!(body.objects[0].key, "prefix1");
        assert_eq!(
            body.objects[1].key,
            "prefix2-and/then.some/stuff-afterwards"
        );
    }
}

#[tokio::test]
#[traced_test]
async fn list_objects_returns_200_prefix_with_like_wildcards() {
    let fixture = Fixture::new(function_name!()).await;

    let ids = fixture.bucket_ids().await;

    for key in [
        "under_score",
        "underXscore",
        "100%-done",
        "100-percent",
        "back\\slash",
        "back%slash",
    ] {
        let res = fixture
            .client
            .put(&format!(
                "/o/{}/{}",
                ids.private_id,
                key.replace('%', "%25").replace('\\', "%5C")
            ))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .body(b"data".as_slice())
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }

    for (prefix, expected) in [
        ("under_", "under_score"),
        ("100%25", "100%-done"),
        ("back%5C", "back\\slash"),
    ] {
        let res = fixture
            .client
            .get(&format!("/m/objects/{}/{}", ids.private_id, prefix))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let body: ListObjectsResponse = res.json().await;

        assert_eq!(
            body.objects
                .iter()
                .map(|o| o.key.as_str())
                .collect::<Vec<_>>(),
            vec![expected],
            "prefix {prefix}"
        );
    }
}

async fn put_object(fixture: &Fixture, bucket_id: &str, key: &str, body: &[u8]) {
    let res = fixture
        .client
        .put(&format!("/o/{bucket_id}/{key}"))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .body(body.to_vec())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);
}

async fn delete_object(fixture: &Fixture, bucket_id: &str, key: &str) {
    let res = fixture
        .client
        .delete(&format!("/o/{bucket_id}/{key}"))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
}

async fn vacuum(fixture: &Fixture) -> VacuumReport {
    let res = fixture
        .client
        .post("/vacuum")
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    res.json().await
}

#[tokio::test]
#[traced_test]
async fn vacuum_returns_401_missing_bearer_token() {
    let fixture = Fixture::new(function_name!()).await;

    let res = fixture.client.post("/vacuum").send().await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn vacuum_returns_200_purges_deleted_objects() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    // Each is one 10-byte chunk, replicated to 3 nodes.
    put_object(&fixture, &ids.private_id, "keep", b"abc").await;
    put_object(&fixture, &ids.private_id, "gone", b"xyz").await;
    assert_eq!(fixture.stored_blobs().len(), 6);

    delete_object(&fixture, &ids.private_id, "gone").await;

    let report = vacuum(&fixture).await;
    assert!(!report.skipped);
    assert_eq!(report.placements_purged, 3);
    assert_eq!(report.failures, Vec::<String>::new());
    assert_eq!(fixture.stored_blobs().len(), 3);

    let res = fixture
        .client
        .get(&format!("/o/{}/keep", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.bytes().await.as_ref(), b"abc");
}

/// A node that fails 3 deletes in a row is skipped for the rest of the pass, instead of every one
/// of its placements waiting out a failed request. The other nodes are still purged, and the next
/// pass tries it again.
#[tokio::test]
#[traced_test]
async fn vacuum_returns_200_skips_a_node_after_3_failures_in_a_row() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    // Each is one chunk, replicated to all 3 nodes.
    for key in ["a", "b", "c", "d", "e"] {
        put_object(&fixture, &ids.private_id, key, b"abc").await;
        delete_object(&fixture, &ids.private_id, key).await;
    }
    fixture.stop_storage_node("sn-test1");

    let report = vacuum(&fixture).await;

    assert_eq!(report.placements_purged, 10);
    assert_eq!(report.failures.len(), 3, "{:#?}", report.failures);
    assert!(report.failures.iter().all(|f| f.contains("sn-test1")));
    assert_eq!(report.skipped_unreachable, 2);
}

/// A purged object leaves nothing in ant-archive-db: its rows are deleted, so ant-archive-db holds
/// what's stored, and so does its backup.
#[tokio::test]
#[traced_test]
async fn vacuum_returns_200_deletes_rows_of_purged_objects() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    put_object(&fixture, &ids.private_id, "keep", b"abc").await;
    put_object(&fixture, &ids.private_id, "gone", b"xyz").await;
    let placements = fixture
        .count("select count(*) from archive_placement")
        .await;
    delete_object(&fixture, &ids.private_id, "gone").await;

    let report = vacuum(&fixture).await;

    assert_eq!(report.failures, Vec::<String>::new());
    assert_eq!(
        fixture
            .count("select count(*) from archive_placement")
            .await,
        placements / 2
    );
    for (table, rows) in [
        ("archive_object", 1),
        ("archive_key where key = 'gone'", 0),
        ("archive_placement where deleted_at is not null", 0),
        (
            "archive_chunk c where not exists (select 1 from archive_object o where o.object_id = c.object_id)",
            0,
        ),
    ] {
        assert_eq!(
            fixture
                .count(&format!("select count(*) from {table}"))
                .await,
            rows,
            "{table}"
        );
    }
    let res = fixture
        .client
        .get(&format!("/o/{}/keep", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(res.bytes().await.as_ref(), b"abc");
}

/// Placements purged before rows were deleted, only marked: ant-archive-db's 115MB.
#[tokio::test]
#[traced_test]
async fn vacuum_returns_200_deletes_rows_purged_before() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    put_object(&fixture, &ids.private_id, "gone", b"xyz").await;
    delete_object(&fixture, &ids.private_id, "gone").await;
    fixture
        .count("with marked as (update archive_placement set deleted_at = now() returning 1) select count(*) from marked")
        .await;

    let report = vacuum(&fixture).await;

    assert_eq!(report.failures, Vec::<String>::new());
    for table in [
        "archive_placement",
        "archive_shard",
        "archive_chunk",
        "archive_object",
    ] {
        assert_eq!(
            fixture
                .count(&format!("select count(*) from {table}"))
                .await,
            0,
            "{table}"
        );
    }
}

/// An object inside its grace period may still be uploading: its rows stay.
#[tokio::test]
#[traced_test]
async fn vacuum_returns_200_keeps_rows_of_objects_in_grace() {
    let fixture =
        Fixture::new_with_vacuum_grace(function_name!(), chrono::Duration::hours(1)).await;
    let ids = fixture.bucket_ids().await;
    put_object(&fixture, &ids.private_id, "just-deleted", b"abc").await;
    delete_object(&fixture, &ids.private_id, "just-deleted").await;
    let placements = fixture
        .count("select count(*) from archive_placement")
        .await;

    vacuum(&fixture).await;

    assert_eq!(
        fixture
            .count("select count(*) from archive_placement")
            .await,
        placements
    );
    assert_eq!(
        fixture.count("select count(*) from archive_object").await,
        1
    );
}

#[tokio::test]
#[traced_test]
async fn vacuum_returns_200_purges_overwritten_versions() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    put_object(&fixture, &ids.private_id, "versioned", b"v1").await;
    put_object(&fixture, &ids.private_id, "versioned", b"v2").await;
    assert_eq!(fixture.stored_blobs().len(), 6);

    let report = vacuum(&fixture).await;
    assert_eq!(report.placements_purged, 3);
    assert_eq!(fixture.stored_blobs().len(), 3);

    let res = fixture
        .client
        .get(&format!("/o/{}/versioned", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.bytes().await.as_ref(), b"v2");
}

#[tokio::test]
#[traced_test]
async fn vacuum_returns_200_defers_recently_deleted_objects() {
    let fixture =
        Fixture::new_with_vacuum_grace(function_name!(), chrono::Duration::hours(1)).await;
    let ids = fixture.bucket_ids().await;

    put_object(&fixture, &ids.private_id, "just-deleted", b"abc").await;
    delete_object(&fixture, &ids.private_id, "just-deleted").await;

    let report = vacuum(&fixture).await;
    assert_eq!(report.placements_purged, 0);
    assert_eq!(report.deferred, 3);
    assert_eq!(fixture.stored_blobs().len(), 3);

    // Deferred work means the next vacuum can't skip, even with no new activity.
    let report = vacuum(&fixture).await;
    assert!(!report.skipped);
    assert_eq!(report.deferred, 3);
}

#[tokio::test]
#[traced_test]
async fn vacuum_returns_200_deletes_orphans_older_than_grace() {
    let fixture =
        Fixture::new_with_vacuum_grace(function_name!(), chrono::Duration::hours(1)).await;
    let ids = fixture.bucket_ids().await;

    put_object(&fixture, &ids.private_id, "placed", b"abc").await;
    let old = fixture.plant_orphan(
        "obj-failed-upload-00000000-0",
        std::time::Duration::from_secs(2 * 60 * 60),
    );
    let fresh = fixture.plant_orphan("obj-uploading-00000000-0", std::time::Duration::ZERO);

    let report = vacuum(&fixture).await;
    assert_eq!(report.orphans_deleted, 1);
    assert_eq!(report.deferred, 1);
    assert!(!old.exists(), "old orphan should be deleted");
    assert!(fresh.exists(), "fresh orphan may be an upload in progress");

    // Placed blobs are never orphans.
    assert_eq!(fixture.stored_blobs().len(), 3 + 1);
}

#[tokio::test]
#[traced_test]
async fn vacuum_returns_200_skipped_without_new_activity() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    put_object(&fixture, &ids.private_id, "first", b"abc").await;
    delete_object(&fixture, &ids.private_id, "first").await;

    let report = vacuum(&fixture).await;
    assert!(!report.skipped);
    assert_eq!(report.placements_purged, 3);

    let report = vacuum(&fixture).await;
    assert!(report.skipped);

    put_object(&fixture, &ids.private_id, "second", b"abc").await;

    let report = vacuum(&fixture).await;
    assert!(!report.skipped);
    assert_eq!(report.placements_purged, 0);

    let report = vacuum(&fixture).await;
    assert!(report.skipped);
}

#[tokio::test]
#[traced_test]
async fn get_object_returns_200_reuploaded_after_delete() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    put_object(&fixture, &ids.private_id, "phoenix", b"first").await;
    delete_object(&fixture, &ids.private_id, "phoenix").await;
    put_object(&fixture, &ids.private_id, "phoenix", b"second").await;

    {
        let res = fixture
            .client
            .get(&format!("/o/{}/phoenix", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.bytes().await.as_ref(), b"second");
    }

    {
        let res = fixture
            .client
            .get(&format!("/m/objects/{}/phoenix", ids.private_id))
            .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);

        let body: ListObjectsResponse = res.json().await;
        assert_eq!(
            body.objects
                .iter()
                .map(|o| o.key.as_str())
                .collect::<Vec<_>>(),
            vec!["phoenix"]
        );
    }
}

/// A body that never arrives. The server answers these from Content-Length alone, and closes
/// with nothing unread: closing on bytes it never read resets the connection, and the client can
/// lose the answer.
fn unsent_body() -> reqwest::Body {
    reqwest::Body::wrap_stream(futures::stream::pending::<Result<Vec<u8>, std::io::Error>>())
}

/// ant-data-farm's hourly backup grew past a gibibyte, and was refused for it until the limit was
/// raised. With no room it's placement that refuses it, before reading any of it.
#[tokio::test]
#[traced_test]
async fn put_object_returns_507_over_1_gib_with_no_capacity() {
    let fixture = Fixture::new_with_capacity(function_name!(), 0).await;
    let ids = fixture.bucket_ids().await;
    let len = 1024 * 1024 * 1024 + 1;

    let res = fixture
        .client
        .put(&format!("/o/{}/backup.sql", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .header("Content-Length", &len.to_string())
        .body(unsent_body())
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::INSUFFICIENT_STORAGE);
}

#[tokio::test]
#[traced_test]
async fn put_object_returns_413_over_max_object_bytes() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    let len = MAX_OBJECT_BYTES + 1;

    let res = fixture
        .client
        .put(&format!("/o/{}/backup.sql", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .header("Content-Length", &len.to_string())
        .body(unsent_body())
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

// A 3-byte object is one chunk of 3 + 16 (AES-GCM tag) bytes, and replication stores
// that whole shard on each node.
const ABC_SHARD_BYTES: i64 = 3 + 16;

#[tokio::test]
#[traced_test]
async fn put_object_returns_201_shard_exactly_fills_capacity() {
    let fixture = Fixture::new_with_capacity(function_name!(), ABC_SHARD_BYTES).await;
    let ids = fixture.bucket_ids().await;

    put_object(&fixture, &ids.private_id, "fits", b"abc").await;
}

#[tokio::test]
#[traced_test]
async fn put_object_returns_507_shard_one_byte_over_capacity() {
    let fixture = Fixture::new_with_capacity(function_name!(), ABC_SHARD_BYTES - 1).await;
    let ids = fixture.bucket_ids().await;

    let res = fixture
        .client
        .put(&format!("/o/{}/too-big", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .body(b"abc".as_slice())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::INSUFFICIENT_STORAGE);
}

#[tokio::test]
#[traced_test]
async fn vacuum_returns_200_already_running_on_another_instance() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    put_object(&fixture, &ids.private_id, "gone", b"abc").await;
    delete_object(&fixture, &ids.private_id, "gone").await;

    fixture
        .db
        .acquire_job_lease("vacuum", "other-instance", 60 * 60)
        .await
        .unwrap()
        .expect("lease should be free");

    let report = vacuum(&fixture).await;
    assert!(report.already_running);
    assert_eq!(report.placements_purged, 0);
    assert_eq!(fixture.stored_blobs().len(), 3);

    fixture
        .db
        .release_job_lease("vacuum", "other-instance", None, false)
        .await
        .unwrap();

    let report = vacuum(&fixture).await;
    assert!(!report.already_running);
    assert_eq!(report.placements_purged, 3);
}

#[tokio::test]
#[traced_test]
async fn vacuum_returns_200_takes_over_expired_lease() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    put_object(&fixture, &ids.private_id, "gone", b"abc").await;
    delete_object(&fixture, &ids.private_id, "gone").await;

    // An instance that died mid-vacuum, whose lease has run out.
    fixture
        .db
        .acquire_job_lease("vacuum", "dead-instance", 0)
        .await
        .unwrap()
        .expect("lease should be free");

    let report = vacuum(&fixture).await;
    assert!(!report.already_running);
    assert_eq!(report.placements_purged, 3);
}

#[tokio::test]
#[traced_test]
async fn vacuum_returns_200_skipped_on_another_instance() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    put_object(&fixture, &ids.private_id, "gone", b"abc").await;
    delete_object(&fixture, &ids.private_id, "gone").await;

    let report = vacuum(&fixture).await;
    assert_eq!(report.placements_purged, 3);

    let other = fixture.new_instance("second-instance").await;
    let res = other
        .post("/vacuum")
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let report: VacuumReport = res.json().await;
    assert!(
        report.skipped,
        "the last vacuum's result is shared through the database"
    );
}

#[tokio::test]
#[traced_test]
async fn get_object_returns_200_storage_node_unreachable() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    put_object(&fixture, &ids.private_id, "resilient", b"abc").await;

    // Reads try shards in index order, so stop the node holding shard 0.
    let object = fixture
        .db
        .get_current_object(&ids.private_id, "resilient")
        .await
        .unwrap()
        .unwrap();
    let chunks = fixture
        .db
        .list_chunks_for_object(&object.object_id)
        .await
        .unwrap();
    let placements = fixture
        .db
        .list_chunk_shard_placements(&chunks[0].chunk_id)
        .await
        .unwrap();
    fixture.stop_storage_node(&placements[0].storage_node_id);

    let res = fixture
        .client
        .get(&format!("/o/{}/resilient", ids.private_id))
        .header("Authorization", &format!("Bearer {TEST_BEARER_TOKEN}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.bytes().await.as_ref(), b"abc");
}
