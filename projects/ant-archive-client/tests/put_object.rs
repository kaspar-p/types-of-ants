use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use ant_archive_client::AntArchiveClient;
use ant_library::sd::{Role, reader::ServiceDiscovery, writer::ServiceDiscoveryWriter};
use ant_library_test::consul_fixture::ConsulFixture;
use axum::{Router, body::Body, http::HeaderMap, routing::put};
use futures::StreamExt;

/// This process's resident memory, in bytes.
fn resident() -> u64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8(out.stdout)
        .unwrap()
        .trim()
        .parse::<u64>()
        .unwrap()
        * 1024
}

/// A backup is bigger than its host's memory: it's sent as it's read, never held whole.
#[tokio::test(flavor = "multi_thread")]
async fn put_object_returns_201_streaming_a_file_in_chunks() {
    const SIZE: u64 = 512 * 1024 * 1024;

    // ant-archive, counting what it's sent.
    let received = Arc::new(AtomicU64::new(0));
    let length = Arc::new(AtomicU64::new(0));
    let (got, said) = (received.clone(), length.clone());
    let app = Router::new().route(
        "/o/{bucket}/{*key}",
        put(move |headers: HeaderMap, body: Body| async move {
            let declared = headers
                .get("content-length")
                .and_then(|v| v.to_str().ok()?.parse().ok())
                .unwrap_or(0);
            said.store(declared, Ordering::SeqCst);
            let mut stream = body.into_data_stream();
            while let Some(chunk) = stream.next().await {
                got.fetch_add(chunk.unwrap().len() as u64, Ordering::SeqCst);
            }
            axum::http::StatusCode::CREATED
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let consul = ConsulFixture::new().await;
    ServiceDiscoveryWriter::new(consul.port())
        .register_remote_service("ant-archive", "archive-node", "127.0.0.1", port, Role::Prod)
        .await
        .unwrap();
    let client = AntArchiveClient::new(
        Arc::new(ServiceDiscovery::new(consul.port(), Role::Prod)),
        "a-token",
        None,
    );

    // Sparse: as big as a backup, without the disk.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("backup.sql");
    std::fs::File::create(&path).unwrap().set_len(SIZE).unwrap();

    let before = resident();
    let done = Arc::new(AtomicBool::new(false));
    let peak = Arc::new(AtomicU64::new(before));
    let (watching, highest) = (done.clone(), peak.clone());
    let sampler = std::thread::spawn(move || {
        while !watching.load(Ordering::SeqCst) {
            highest.fetch_max(resident(), Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(20));
        }
    });

    let file = tokio::fs::File::open(&path).await.unwrap();
    let chunks = tokio_util::io::ReaderStream::with_capacity(file, 4 * 1024 * 1024);
    client
        .put_object("b-test", "backups/backup.sql", chunks, SIZE)
        .await
        .unwrap();
    done.store(true, Ordering::SeqCst);
    sampler.join().unwrap();

    assert_eq!(received.load(Ordering::SeqCst), SIZE);
    assert_eq!(
        length.load(Ordering::SeqCst),
        SIZE,
        "ant-archive places shards by Content-Length"
    );
    let grew = peak.load(Ordering::SeqCst).saturating_sub(before);
    assert!(
        grew < 128 * 1024 * 1024,
        "memory grew {} MiB sending {} MiB",
        grew >> 20,
        SIZE >> 20
    );
}
