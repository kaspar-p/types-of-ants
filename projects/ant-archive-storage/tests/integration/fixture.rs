use std::{
    env::set_var,
    fs::{create_dir_all, remove_dir_all},
    path::{Path, PathBuf},
};

use aes_gcm::{
    aead::{Aead, Generate, KeyInit},
    Aes256Gcm, Key, Nonce,
};
use ant_archive_storage::{make_routes, metrics::Metrics, AntArchiveStorageState};
use ant_library::metrics::Telemetry;
use ant_library_test::axum_test_client::TestClient;

const TEST_TEK: [u8; 32] = [42u8; 32];

pub struct TestFixture {
    pub root: PathBuf,
    pub client: TestClient,
    /// `/metrics`, served apart from the API like in prod.
    pub metrics: TestClient,
    pub state: AntArchiveStorageState,
}

impl Drop for TestFixture {
    fn drop(&mut self) {
        remove_dir_all(self.root.clone()).unwrap();
    }
}

impl TestFixture {
    /// Stops the server and starts another on the same blobs, like a node's restart.
    pub async fn restart(&mut self) {
        (self.client, self.metrics, self.state) = serve(&self.root).await;
    }

    /// Wraps `content` as the outer blob that the ant-archive router sends to storage.
    ///
    /// Mirrors the router's upload path: produces a fake inner (nonce || content || tag,
    /// length >= 28) then AES-GCM-encrypts it with TEST_TEK to form the outer blob.
    ///
    /// Returns (outer_bytes, "X-Ant-Tek" header value).
    pub fn make_outer_blob(&self, content: &[u8]) -> (Vec<u8>, String) {
        // Fake inner: 12-byte nonce prefix + content + 16-byte tag suffix.
        // Guarantees len(inner) = 28 + content.len() >= 28.
        let mut inner = vec![0u8; 12];
        inner.extend_from_slice(content);
        inner.extend_from_slice(&[0u8; 16]);

        let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(TEST_TEK));
        let nonce = Nonce::generate();
        let ciphertext = cipher.encrypt(&nonce, inner.as_slice()).unwrap();

        let mut outer = nonce.to_vec();
        outer.extend(ciphertext);

        let tek_header = base16ct::lower::encode_string(&TEST_TEK);
        (outer, tek_header)
    }
}

pub async fn test_router_no_auth(name: &str) -> TestFixture {
    unsafe {
        set_var(
            "TYPESOFANTS_SECRET_DIR",
            PathBuf::from(dotenv::var("CARGO_MANIFEST_DIR").unwrap())
                .join("tests")
                .join("integration")
                .join("test-secrets"),
        );
    }

    let root = PathBuf::from(dotenv::var("CARGO_MANIFEST_DIR").unwrap())
        .join("tests")
        .join("integration")
        .join("test-blobs")
        .join(name);
    create_dir_all(&root).unwrap();

    let (client, metrics, state) = serve(&root).await;
    TestFixture {
        client,
        metrics,
        state,
        root,
    }
}

/// A server for the blobs under `root`, as main starts one: its API, its metrics and its state.
async fn serve(root: &Path) -> (TestClient, TestClient, AntArchiveStorageState) {
    let mut telemetry = Telemetry::new("ant-archive-storage");
    let metrics = telemetry.register(Metrics::register);
    let state = AntArchiveStorageState::load(root.to_path_buf(), metrics)
        .await
        .unwrap();
    let api = make_routes(state.clone(), &telemetry).unwrap();
    (
        TestClient::new(api).await,
        TestClient::new(telemetry.metrics_router()).await,
        state,
    )
}

pub async fn test_router_auth(name: &str) -> (TestFixture, String) {
    let fixture = test_router_no_auth(name).await;
    // "user:test-password" base64-encoded for Basic auth
    (fixture, "Basic dXNlcjp0ZXN0LXBhc3N3b3Jk".to_string())
}
