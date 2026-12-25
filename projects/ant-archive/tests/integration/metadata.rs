//! `/m` and `/buckets`: what ant-archive-db records about buckets, objects, their chunks and the
//! storage nodes they're placed on, and the pages they're listed in.

use std::collections::HashSet;

use ant_archive_client::{
    buckets::BucketList,
    metadata::{ListChunksResponse, ListNodesResponse, ListObjectsResponse, ObjectMetadata},
    pages::{NEXT_TOKEN_HEADER, PAGE_SIZE},
};
use ant_library_test::axum_test_client::TestResponse;
use http::StatusCode;
use stdext::function_name;
use tracing_test::traced_test;

use crate::{
    fixture::{Fixture, TEST_BEARER_TOKEN, TEST_METADATA_READER_TOKEN},
    put_object,
};

async fn get(fixture: &Fixture, path: &str, token: &str) -> TestResponse {
    fixture
        .client
        .get(path)
        .header("Authorization", &format!("Bearer {token}"))
        .send()
        .await
}

fn next_token(res: &TestResponse) -> Option<String> {
    res.headers()
        .get(NEXT_TOKEN_HEADER)
        .map(|v| v.to_str().unwrap().to_string())
}

/// `count` objects of one byte, keyed so they sort in the order they're made.
async fn put_objects(fixture: &Fixture, bucket_id: &str, count: usize) -> Vec<String> {
    let mut keys = vec![];
    for i in 0..count {
        let key = format!("many/{i:04}");
        put_object(fixture, bucket_id, &key, b"a").await;
        keys.push(key);
    }
    keys
}

async fn object_id(fixture: &Fixture, bucket_id: &str, key: &str) -> String {
    let res = get(
        fixture,
        &format!("/m/objects/{bucket_id}/{key}"),
        TEST_BEARER_TOKEN,
    )
    .await;
    let body: ListObjectsResponse = res.json().await;
    body.objects
        .into_iter()
        .find(|o| o.key == key)
        .unwrap_or_else(|| panic!("no object {key}"))
        .id
}

#[tokio::test]
#[traced_test]
async fn list_nodes_returns_401_missing_bearer_token() {
    let fixture = Fixture::new(function_name!()).await;

    let res = fixture.client.get("/m/nodes").send().await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn list_nodes_returns_403_without_capability() {
    let fixture = Fixture::new(function_name!()).await;

    let res = get(&fixture, "/m/nodes", TEST_BEARER_TOKEN).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
#[traced_test]
async fn list_nodes_returns_200_with_what_is_placed() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    // 3 chunks of at most 10 bytes, each replicated to 3 nodes.
    put_object(&fixture, &ids.private_id, "placed", &[7u8; 25]).await;

    let res = get(&fixture, "/m/nodes", TEST_METADATA_READER_TOKEN).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(next_token(&res), None);
    let body: ListNodesResponse = res.json().await;

    assert_eq!(
        body.nodes
            .iter()
            .map(|n| (
                n.storage_node_id.as_str(),
                n.host_id.as_str(),
                n.capacity_bytes
            ))
            .collect::<Vec<_>>(),
        vec![
            ("sn-test1", "sn1", 1024 * 1024 * 1024),
            ("sn-test2", "sn2", 1024 * 1024 * 1024),
            ("sn-test3", "sn3", 1024 * 1024 * 1024),
            ("sn-test4", "sn4", 0),
        ]
    );
    assert_eq!(body.nodes.iter().map(|n| n.placements).sum::<i64>(), 9);
    // Each shard is placed once, so the nodes hold every shard's bytes between them.
    assert_eq!(
        body.nodes.iter().map(|n| n.used_bytes).sum::<i64>(),
        fixture
            .count("select sum(shard_size_bytes)::bigint from archive_shard")
            .await
    );
    assert!(
        body.nodes
            .iter()
            .all(|n| n.is_active && n.protocol == "http")
    );
}

#[tokio::test]
#[traced_test]
async fn list_nodes_returns_200_pages_with_next_token() {
    let fixture = Fixture::new(function_name!()).await;
    // After the fixture's 4, sorting after them.
    for i in 0..PAGE_SIZE {
        fixture
            .db
            .register_storage_node(&format!("sn-z{i:03}"), &format!("z{i:03}"), 0, "http")
            .await
            .unwrap();
    }

    let first = get(&fixture, "/m/nodes", TEST_METADATA_READER_TOKEN).await;
    assert_eq!(first.status(), StatusCode::OK);
    let token = next_token(&first).expect("a second page");
    let first: ListNodesResponse = first.json().await;
    assert_eq!(first.nodes.len(), PAGE_SIZE);

    let second = get(
        &fixture,
        &format!("/m/nodes?next_token={token}"),
        TEST_METADATA_READER_TOKEN,
    )
    .await;
    assert_eq!(second.status(), StatusCode::OK);
    assert_eq!(next_token(&second), None);
    let second: ListNodesResponse = second.json().await;
    assert_eq!(second.nodes.len(), 4);

    let ids: Vec<String> = first
        .nodes
        .iter()
        .chain(&second.nodes)
        .map(|n| n.storage_node_id.clone())
        .collect();
    let mut sorted = ids.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(ids, sorted);
}

#[tokio::test]
#[traced_test]
async fn list_nodes_returns_400_malformed_next_token() {
    let fixture = Fixture::new(function_name!()).await;

    let res = get(
        &fixture,
        "/m/nodes?next_token=not-a-token",
        TEST_METADATA_READER_TOKEN,
    )
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[traced_test]
async fn list_objects_returns_200_whole_bucket_without_prefix() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    put_object(&fixture, &ids.private_id, "b/second", b"2").await;
    put_object(&fixture, &ids.private_id, "a/first", b"1").await;

    let res = get(
        &fixture,
        &format!("/m/objects/{}", ids.private_id),
        TEST_BEARER_TOKEN,
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let body: ListObjectsResponse = res.json().await;
    assert_eq!(
        body.objects
            .iter()
            .map(|o| o.key.as_str())
            .collect::<Vec<_>>(),
        vec!["a/first", "b/second"]
    );
}

/// What an ant-archive-client from before pages, like a deployed ant-backing-it-up, still gets.
#[tokio::test]
#[traced_test]
async fn list_objects_returns_200_every_object_without_next_token() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    let keys = put_objects(&fixture, &ids.private_id, PAGE_SIZE + 1).await;

    let res = get(
        &fixture,
        &format!("/m/objects/{}/many/", ids.private_id),
        TEST_BEARER_TOKEN,
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(next_token(&res), None);
    let body: ListObjectsResponse = res.json().await;
    assert_eq!(
        body.objects.into_iter().map(|o| o.key).collect::<Vec<_>>(),
        keys
    );
}

#[tokio::test]
#[traced_test]
async fn list_objects_returns_200_pages_with_next_token() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    let keys = put_objects(&fixture, &ids.private_id, PAGE_SIZE + 1).await;

    let first = get(
        &fixture,
        &format!("/m/objects/{}/many/?next_token=", ids.private_id),
        TEST_BEARER_TOKEN,
    )
    .await;
    assert_eq!(first.status(), StatusCode::OK);
    let token = next_token(&first).expect("a second page");
    let first: ListObjectsResponse = first.json().await;

    let second = get(
        &fixture,
        &format!("/m/objects/{}/many/?next_token={token}", ids.private_id),
        TEST_BEARER_TOKEN,
    )
    .await;
    assert_eq!(second.status(), StatusCode::OK);
    assert_eq!(next_token(&second), None);
    let second: ListObjectsResponse = second.json().await;

    assert_eq!(first.objects.len(), PAGE_SIZE);
    assert_eq!(
        first
            .objects
            .into_iter()
            .chain(second.objects)
            .map(|o| o.key)
            .collect::<Vec<_>>(),
        keys
    );
}

#[tokio::test]
#[traced_test]
async fn list_objects_returns_200_sizes_and_chunks() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    put_object(&fixture, &ids.private_id, "sized", &[7u8; 25]).await;

    let res = get(
        &fixture,
        &format!("/m/objects/{}/sized", ids.private_id),
        TEST_BEARER_TOKEN,
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let body: ListObjectsResponse = res.json().await;
    let object = &body.objects[0];

    assert_eq!(object.bucket_id, ids.private_id);
    assert_eq!(object.size_bytes, 25);
    assert_eq!(object.chunks, 3);
    assert_eq!(object.complete_chunks, 3);
    assert!(!object.chunk_strategy.is_empty());
    assert!(!object.redundancy_strategy.is_empty());
    assert!(!object.kek_id.is_empty());
    assert_eq!(object.kek_alias.as_deref(), Some("default"));
    assert_eq!(object.deleted_at, None);
}

#[tokio::test]
#[traced_test]
async fn list_objects_returns_200_another_clients_bucket_with_capability() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    put_object(&fixture, &ids.private_id, "theirs", b"x").await;

    let res = get(
        &fixture,
        &format!("/m/objects/{}", ids.private_id),
        TEST_METADATA_READER_TOKEN,
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let body: ListObjectsResponse = res.json().await;
    assert_eq!(body.objects[0].key, "theirs");
}

#[tokio::test]
#[traced_test]
async fn list_objects_returns_400_malformed_next_token() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    let res = get(
        &fixture,
        &format!("/m/objects/{}?next_token=not-a-token", ids.private_id),
        TEST_BEARER_TOKEN,
    )
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[traced_test]
async fn list_objects_returns_200_client_follows_every_page() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    let keys = put_objects(&fixture, &ids.private_id, PAGE_SIZE + 1).await;

    let objects = fixture
        .archive_client(TEST_BEARER_TOKEN)
        .await
        .list_objects(&ids.private_id, "many/")
        .await
        .unwrap();

    assert_eq!(objects.into_iter().map(|o| o.key).collect::<Vec<_>>(), keys);
}

/// `?` and `#` would end a URL's path, and `%` start an escape, if the client sent them raw.
#[tokio::test]
#[traced_test]
async fn put_object_returns_201_client_key_with_url_characters() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    let client = fixture.archive_client(TEST_BEARER_TOKEN).await;
    let key = "odd/a?b#c%20d e";

    client
        .put_object(
            &ids.private_id,
            key,
            futures::stream::iter([Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"odd"))]),
            3,
        )
        .await
        .unwrap();

    assert_eq!(
        client.get_object(&ids.private_id, key).await.unwrap(),
        Some(b"odd".to_vec())
    );
    assert_eq!(
        client
            .list_objects(&ids.private_id, "odd/a?")
            .await
            .unwrap()
            .into_iter()
            .map(|o| o.key)
            .collect::<Vec<_>>(),
        vec![key]
    );
    assert!(client.delete(&ids.private_id, key).await.unwrap());
}

#[tokio::test]
#[traced_test]
async fn get_object_metadata_returns_200_overwritten_object() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    put_object(&fixture, &ids.private_id, "versioned", b"old").await;
    let old_id = object_id(&fixture, &ids.private_id, "versioned").await;
    put_object(&fixture, &ids.private_id, "versioned", b"newer").await;

    let res = get(
        &fixture,
        &format!("/m/object/{old_id}"),
        TEST_METADATA_READER_TOKEN,
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let object: ObjectMetadata = res.json().await;

    assert_eq!(object.id, old_id);
    assert_eq!(object.bucket_id, ids.private_id);
    assert_eq!(object.key, "versioned");
    assert_eq!(object.size_bytes, 3);
    assert!(object.deleted_at.is_some());
}

#[tokio::test]
#[traced_test]
async fn get_object_metadata_returns_404_missing_object() {
    let fixture = Fixture::new(function_name!()).await;

    let res = get(
        &fixture,
        "/m/object/obj-missing",
        TEST_METADATA_READER_TOKEN,
    )
    .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
#[traced_test]
async fn get_object_metadata_returns_403_without_capability() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    put_object(&fixture, &ids.private_id, "mine", b"x").await;
    let id = object_id(&fixture, &ids.private_id, "mine").await;

    let res = get(&fixture, &format!("/m/object/{id}"), TEST_BEARER_TOKEN).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
#[traced_test]
async fn list_chunks_returns_200_shards_and_their_nodes() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    put_object(&fixture, &ids.private_id, "chunked", &[7u8; 25]).await;
    let id = object_id(&fixture, &ids.private_id, "chunked").await;

    let res = get(
        &fixture,
        &format!("/m/chunks/{id}"),
        TEST_METADATA_READER_TOKEN,
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(next_token(&res), None);
    let body: ListChunksResponse = res.json().await;

    assert_eq!(
        body.chunks
            .iter()
            .map(|c| (c.chunk_index, c.chunk_size_bytes, c.is_complete))
            .collect::<Vec<_>>(),
        vec![(0, 10, true), (1, 10, true), (2, 5, true)]
    );
    for chunk in &body.chunks {
        assert_eq!(
            chunk
                .shards
                .iter()
                .map(|s| s.shard_index)
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        let nodes: HashSet<&str> = chunk
            .shards
            .iter()
            .flat_map(|s| &s.placements)
            .map(|p| p.storage_node_id.as_str())
            .collect();
        assert_eq!(nodes.len(), 3, "a chunk's shards are on 3 nodes");
        for shard in &chunk.shards {
            assert_eq!(shard.placements.len(), 1);
            let placement = &shard.placements[0];
            assert_eq!(
                placement.host_id,
                placement.storage_node_id.replace("sn-test", "sn")
            );
            assert!(!placement.storage_key.is_empty());
            assert!(
                !shard.shard_checksum.is_empty()
                    && shard
                        .shard_checksum
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            );
        }
    }
}

#[tokio::test]
#[traced_test]
async fn list_chunks_returns_200_pages_with_next_token() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    // 101 chunks of 10 bytes.
    put_object(
        &fixture,
        &ids.private_id,
        "long",
        &[7u8; 10 * (PAGE_SIZE + 1)],
    )
    .await;
    let id = object_id(&fixture, &ids.private_id, "long").await;

    let first = get(
        &fixture,
        &format!("/m/chunks/{id}"),
        TEST_METADATA_READER_TOKEN,
    )
    .await;
    assert_eq!(first.status(), StatusCode::OK);
    let token = next_token(&first).expect("a second page");
    let first: ListChunksResponse = first.json().await;

    let second = get(
        &fixture,
        &format!("/m/chunks/{id}?next_token={token}"),
        TEST_METADATA_READER_TOKEN,
    )
    .await;
    assert_eq!(second.status(), StatusCode::OK);
    assert_eq!(next_token(&second), None);
    let second: ListChunksResponse = second.json().await;

    assert_eq!(
        first
            .chunks
            .iter()
            .chain(&second.chunks)
            .map(|c| c.chunk_index)
            .collect::<Vec<_>>(),
        (0..=PAGE_SIZE as i32).collect::<Vec<_>>()
    );
}

#[tokio::test]
#[traced_test]
async fn list_chunks_returns_404_missing_object() {
    let fixture = Fixture::new(function_name!()).await;

    let res = get(
        &fixture,
        "/m/chunks/obj-missing",
        TEST_METADATA_READER_TOKEN,
    )
    .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
#[traced_test]
async fn list_chunks_returns_403_without_capability() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;
    put_object(&fixture, &ids.private_id, "mine", b"x").await;
    let id = object_id(&fixture, &ids.private_id, "mine").await;

    let res = get(&fixture, &format!("/m/chunks/{id}"), TEST_BEARER_TOKEN).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
#[traced_test]
async fn list_buckets_returns_200_every_bucket_with_capability() {
    let fixture = Fixture::new(function_name!()).await;
    let ids = fixture.bucket_ids().await;

    let res = get(&fixture, "/buckets", TEST_METADATA_READER_TOKEN).await;
    assert_eq!(res.status(), StatusCode::OK);
    let body: BucketList = res.json().await;

    let listed: Vec<String> = body.buckets.into_iter().map(|b| b.bucket_id).collect();
    // Another client's, the reader owning none, as well as the seed's.
    for own in [ids.private_id, ids.public_id, ids.internal_id] {
        assert!(listed.contains(&own), "{own} in {listed:?}");
    }
    assert_eq!(
        listed.len() as i64,
        fixture.count("select count(*) from archive_bucket").await
    );
    assert!(listed.is_sorted());
}

#[tokio::test]
#[traced_test]
async fn list_buckets_returns_200_pages_with_next_token() {
    let fixture = Fixture::new(function_name!()).await;
    let owner = fixture.bucket_ids().await;
    let client_id = fixture
        .db
        .get_bucket(&owner.private_id)
        .await
        .unwrap()
        .unwrap()
        .client_id;
    for i in 0..PAGE_SIZE {
        fixture
            .db
            .create_bucket(&format!("b-z{i:03}"), &client_id, false, "private")
            .await
            .unwrap();
    }
    let total = PAGE_SIZE + 3;

    // Without a token, every bucket at once, as before buckets paged.
    let everything = get(&fixture, "/buckets", TEST_BEARER_TOKEN).await;
    assert_eq!(next_token(&everything), None);
    let everything: BucketList = everything.json().await;
    assert_eq!(everything.buckets.len(), total);

    let first = get(&fixture, "/buckets?next_token=", TEST_BEARER_TOKEN).await;
    let token = next_token(&first).expect("a second page");
    let first: BucketList = first.json().await;
    let second = get(
        &fixture,
        &format!("/buckets?next_token={token}"),
        TEST_BEARER_TOKEN,
    )
    .await;
    assert_eq!(next_token(&second), None);
    let second: BucketList = second.json().await;

    assert_eq!(first.buckets.len(), PAGE_SIZE);
    assert_eq!(
        first
            .buckets
            .into_iter()
            .chain(second.buckets)
            .map(|b| b.bucket_id)
            .collect::<Vec<_>>(),
        everything
            .buckets
            .into_iter()
            .map(|b| b.bucket_id)
            .collect::<Vec<_>>()
    );
}
