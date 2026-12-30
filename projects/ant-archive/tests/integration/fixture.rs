use std::{
    collections::HashMap,
    env::set_var,
    fs::{create_dir_all, remove_dir_all},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use ant_archive::{AntArchiveDb, AntArchiveState, make_routes, metrics::Metrics as ArchiveMetrics};
use ant_archive_client::{
    AntArchiveClient,
    buckets::{BucketList, Visibility},
};
use ant_archive_db::ClientCapabilities;
use ant_archive_storage::{
    AntArchiveStorageState, make_routes as make_storage_routes, metrics::Metrics,
};
use ant_library::{
    db::TypesOfAntsDatabase as _,
    identity::service_name,
    rng::TestSeededRng,
    sd::{Role, reader::ServiceDiscovery, writer::ServiceDiscoveryWriter},
    serve::serve_mtls,
    tls::{Files, Mtls, serving_in},
};
use ant_library_test::{
    axum_test_client::TestClient, consul_fixture::ConsulFixture, db::TestDatabase, tls_fixture::Ca,
};
use tempfile::TempDir;
use tokio::{net::TcpListener, task::JoinHandle};

pub const TEST_BEARER_TOKEN: &str = "test-bearer-token-for-ant-archive";
/// A client owning no buckets, that can read every bucket's metadata, like ant-archive-fe.
pub const TEST_METADATA_READER_TOKEN: &str = "test-bearer-token-for-a-metadata-reader";
const TEST_BUCKET_ID: &str = "b-testbucket";
const TEST_PUBLIC_BUCKET_ID: &str = "b-testpublic";
const TEST_INTERNAL_BUCKET_ID: &str = "b-testinternal";

pub struct BucketIds {
    pub private_id: String,
    pub public_id: String,
    pub internal_id: String,
}

pub struct StorageNode {
    pub port: u16,
    /// How long each PUT waits before it's handled, like a node with a slow link or disk.
    put_latency_ms: Arc<AtomicU64>,
    pub root: PathBuf,
    _handle: Arc<JoinHandle<()>>,
}

impl Drop for StorageNode {
    fn drop(&mut self) {
        let _ = remove_dir_all(&self.root);
    }
}

impl StorageNode {
    /// Serving `mtls`, as a node on a host does.
    pub async fn new(name: &str, bind_host: &str, mtls: Mtls) -> Self {
        let root = PathBuf::from(dotenv::var("CARGO_MANIFEST_DIR").unwrap())
            .join("tests")
            .join("integration")
            .join("test-blobs")
            .join(name);
        create_dir_all(&root).unwrap();

        let addr = format!("{bind_host}:0");
        let listener = TcpListener::bind(&addr)
            .await
            .unwrap_or_else(|_| panic!("could not bind ephemeral storage socket: {addr}"));
        let port = listener.local_addr().unwrap().port();

        let mut telemetry = ant_library::metrics::Telemetry::new("ant-archive-storage");
        let metrics = telemetry.register(Metrics::register);
        let state = AntArchiveStorageState::load(root.clone(), metrics)
            .await
            .unwrap();
        let put_latency_ms = Arc::new(AtomicU64::new(0));
        let latency = put_latency_ms.clone();
        let app = make_storage_routes(state, &telemetry)
            .unwrap()
            .layer(axum::middleware::from_fn(
                move |req: axum::extract::Request, next: axum::middleware::Next| {
                    let latency = latency.clone();
                    async move {
                        if req.method() == http::Method::PUT {
                            let ms = latency.load(Ordering::Relaxed);
                            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                        }
                        next.run(req).await
                    }
                },
            ));

        let join = tokio::spawn(async move {
            serve_mtls(listener, app, mtls)
                .await
                .expect("storage server error");
        });

        StorageNode {
            port,
            put_latency_ms,
            root,
            _handle: Arc::new(join),
        }
    }
}

pub struct Fixture {
    pub client: TestClient,
    /// ant-archive's `/metrics`, served apart from the API like in prod.
    pub metrics: TestClient,
    pub bearer_token: String,
    pub db: AntArchiveDb,
    pub sd: Arc<ServiceDiscovery>,
    pub consul_port: u16,
    vacuum_grace: chrono::Duration,
    replication_factor: i32,
    _db: TestDatabase,
    _storages: Vec<StorageNode>,
    _consul: ConsulFixture,
    /// ant-archive's identity, which the storage nodes admit.
    identity: Files,
    /// The storage nodes' certificate and ant-archive's, kept until the fixture drops.
    _certificates: (TempDir, TempDir),
}

impl Fixture {
    pub async fn new(name: &str) -> Self {
        Self::new_with_capacity(name, 1024 * 1024 * 1024).await
    }

    pub async fn bucket_ids(&self) -> BucketIds {
        let body: BucketList = self
            .client
            .get("/buckets")
            .header("Authorization", &format!("Bearer {}", self.bearer_token))
            .send()
            .await
            .json()
            .await;

        let find = |v: Visibility| {
            body.buckets
                .iter()
                .find(|b| b.visibility == v)
                .map(|b| b.bucket_id.clone())
                .unwrap_or_else(|| panic!("no {:?} bucket found", stringify!(v)))
        };

        BucketIds {
            private_id: find(Visibility::Private),
            public_id: find(Visibility::Public),
            internal_id: find(Visibility::Internal),
        }
    }

    pub async fn new_with_capacities(name: &str, capacities: HashMap<String, i64>) -> Self {
        Self::build(
            name,
            capacities,
            chrono::Duration::zero(),
            ant_archive::DEFAULT_REPLICATION_FACTOR,
        )
        .await
    }

    /// Only sn-test1 has room, so an upload fits only if `replication_factor` is 1.
    pub async fn new_with_replication_factor(name: &str, replication_factor: i32) -> Self {
        let mut map = HashMap::new();
        map.insert("sn-test1".to_string(), 1024 * 1024 * 1024);

        Self::build(name, map, chrono::Duration::zero(), replication_factor).await
    }

    pub async fn new_with_vacuum_grace(name: &str, vacuum_grace: chrono::Duration) -> Self {
        let mut map = HashMap::new();
        map.insert("sn-test1".to_string(), 1024 * 1024 * 1024);
        map.insert("sn-test2".to_string(), 1024 * 1024 * 1024);
        map.insert("sn-test3".to_string(), 1024 * 1024 * 1024);

        Self::build(
            name,
            map,
            vacuum_grace,
            ant_archive::DEFAULT_REPLICATION_FACTOR,
        )
        .await
    }

    async fn build(
        name: &str,
        capacities: HashMap<String, i64>,
        vacuum_grace: chrono::Duration,
        replication_factor: i32,
    ) -> Self {
        unsafe {
            set_var(
                "TYPESOFANTS_SECRET_DIR",
                PathBuf::from(dotenv::var("CARGO_MANIFEST_DIR").unwrap())
                    .join("tests")
                    .join("integration")
                    .join("test-secrets"),
            );
            // The storage nodes serve as prod's, admitting prod's callers.
            set_var("TYPESOFANTS_ENV", "prod");
        }
        let ca = Ca::new("test root");
        let storage_certificate = ca.issue(&service_name("ant-archive-storage", "prod"));
        let archive_certificate = ca.issue(&service_name("ant-archive", "prod"));
        let storage_project = PathBuf::from(dotenv::var("CARGO_MANIFEST_DIR").unwrap())
            .join("../ant-archive-storage");

        let consul = ConsulFixture::new().await;
        let db = TestDatabase::new("ant-archive-db").await;

        let mut storages = vec![];
        for (suffix, host) in [
            // Hosts need to match the credentials in the test secrets file
            ("sn1", "127.0.0.1"),
            ("sn2", "127.0.0.1"),
            ("sn3", "127.0.0.1"),
            // Without room unless a test gives it some, so placement only uses it when asked to.
            ("sn4", "127.0.0.1"),
        ] {
            let node_name = format!("{name}-{suffix}");
            let mtls = serving_in(
                &storage_project,
                Some(Files::new(storage_certificate.path())),
            )
            .unwrap()
            .expect("ant-archive-storage serves mutual TLS");
            let sn = StorageNode::new(&node_name, host, mtls).await;
            register_storage_node(&consul, suffix, host, sn.port).await;
            storages.push(sn);
        }

        let archive_db = AntArchiveDb::connect(&db.config).await.unwrap();
        seed_db(&archive_db, capacities).await;

        let sd = Arc::new(ServiceDiscovery::new(
            consul.port(),
            ant_library::sd::Role::Prod,
        ));
        let (telemetry, metrics) = ant_archive::metrics::telemetry(&archive_db);
        let identity = Files::new(archive_certificate.path());
        let app = make_routes(make_state(
            &archive_db,
            &sd,
            &identity,
            vacuum_grace,
            replication_factor,
            "test-instance",
            metrics,
        ));

        Fixture {
            client: TestClient::new(app).await,
            metrics: TestClient::new(telemetry.metrics_router()).await,
            bearer_token: TEST_BEARER_TOKEN.to_string(),
            db: archive_db,
            sd,
            consul_port: consul.port(),
            vacuum_grace,
            replication_factor,
            _db: db,
            _storages: storages,
            _consul: consul,
            identity,
            _certificates: (storage_certificate, archive_certificate),
        }
    }

    /// ant-archive-client, calling this ant-archive as `token`'s client, found in service
    /// discovery like in prod.
    pub async fn archive_client(&self, token: &str) -> AntArchiveClient {
        let port: u16 = self
            .client
            .base_url()
            .rsplit(':')
            .next()
            .and_then(|p| p.parse().ok())
            .expect("the test client's base URL ends in its port");
        ServiceDiscoveryWriter::new(self.consul_port)
            .register_remote_service("ant-archive", "archive", "127.0.0.1", port, Role::Prod)
            .await
            .expect("failed to register ant-archive with Consul");
        AntArchiveClient::new(self.sd.clone(), token, None)
    }

    /// Another ant-archive instance, sharing this one's database and storage nodes.
    pub async fn new_instance(&self, instance_id: &str) -> TestClient {
        TestClient::new(make_routes(make_state(
            &self.db,
            &self.sd,
            &self.identity,
            self.vacuum_grace,
            self.replication_factor,
            instance_id,
            // Its own, like another process's.
            ArchiveMetrics::register(&mut ant_library::metrics::Registry::default()),
        )))
        .await
    }

    /// Shuts down a storage node's server, so requests to it fail to connect. It stays in
    /// service discovery, like a node that has gone offline.
    pub fn stop_storage_node(&self, storage_node_id: &str) {
        // seed_db registers sn-test1..4 for the sn1..4 nodes, in order.
        let index: usize = storage_node_id
            .strip_prefix("sn-test")
            .and_then(|n| n.parse().ok())
            .expect("storage node id like sn-test1");
        self._storages[index - 1]._handle.abort();
    }

    /// Every storage node's PUTs take `latency` longer.
    pub fn slow_storage_nodes(&self, latency: std::time::Duration) {
        for storage in &self._storages {
            storage
                .put_latency_ms
                .store(latency.as_millis() as u64, Ordering::Relaxed);
        }
    }

    /// What `sql`, a query of one number like a count, returns from ant-archive-db.
    pub async fn count(&self, sql: &str) -> i64 {
        // Migrated already, by the database's own connection.
        let mut config = self._db.config.clone();
        config.migration_dirs = vec![];
        ant_library::db::database_connection(&config)
            .await
            .unwrap()
            .get()
            .await
            .unwrap()
            .query_one(sql, &[])
            .await
            .unwrap()
            .get(0)
    }

    /// Every blob file on every storage node.
    pub fn stored_blobs(&self) -> Vec<PathBuf> {
        fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.map(|e| e.unwrap()) {
                if entry.file_type().unwrap().is_dir() {
                    walk(&entry.path(), out);
                } else if entry.path().extension().is_none() {
                    // Each blob's key is beside it, in a file of its own.
                    out.push(entry.path());
                }
            }
        }

        let mut blobs = vec![];
        for storage in &self._storages {
            walk(&storage.root.join("blobs"), &mut blobs);
        }
        blobs
    }

    /// Writes a blob straight onto the first storage node, with no placement pointing to it,
    /// like a shard left behind by a failed upload.
    pub fn plant_orphan(&self, storage_key: &str, age: std::time::Duration) -> PathBuf {
        let path = ant_archive_storage::blob_path(&self._storages[0].root, storage_key);
        create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(&path).unwrap();
        // The version byte of an empty v1 blob.
        std::io::Write::write_all(&mut &file, &[1u8]).unwrap();
        file.set_modified(std::time::SystemTime::now() - age)
            .unwrap();
        path
    }

    pub async fn new_with_capacity(name: &str, capacity_bytes: i64) -> Self {
        let mut map = HashMap::new();
        map.insert("sn-test1".to_string(), capacity_bytes);
        map.insert("sn-test2".to_string(), capacity_bytes);
        map.insert("sn-test3".to_string(), capacity_bytes);

        Self::new_with_capacities(name, map).await
    }
}

fn make_state(
    db: &AntArchiveDb,
    sd: &Arc<ServiceDiscovery>,
    identity: &Files,
    vacuum_grace: chrono::Duration,
    replication_factor: i32,
    instance_id: &str,
    metrics: ArchiveMetrics,
) -> AntArchiveState {
    AntArchiveState {
        chunk_size: 10, // 10 bytes
        replication_factor,
        db: db.clone(),
        sd: sd.clone(),
        storage: Arc::new(ant_library::http::Client::new(
            sd.clone(),
            ant_archive::placement::STORAGE,
            Some(identity.clone()),
        )),
        rng: Arc::new(TestSeededRng::new(42)),
        metrics,
        vacuum_grace,
        instance_id: instance_id.to_string(),
    }
}

/// A storage node in the catalog, deployed by typesofants serving mutual TLS, as the fleet's are.
async fn register_storage_node(consul: &ConsulFixture, node: &str, host: &str, port: u16) {
    reqwest::Client::new()
        .put(format!(
            "http://localhost:{}/v1/catalog/register",
            consul.port()
        ))
        .json(&serde_json::json!({
            "Node": node,
            "Address": host,
            "Service": {
                "Service": ant_archive::placement::STORAGE,
                "Port": port,
                "Meta": { "role": "prod", "scheme": "https" },
                "Tags": ["typesofants:service"],
            },
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
}

async fn seed_db(db: &AntArchiveDb, capacities: HashMap<String, i64>) {
    db.register_kek("default").await.unwrap();

    // host_id matches the Consul node name (in test_secrets) so resolve_storage_nodes can find it.
    db.register_storage_node(
        "sn-test1",
        "sn1",
        *capacities.get("sn-test1").unwrap_or(&0),
        "http",
    )
    .await
    .unwrap();
    db.register_storage_node(
        "sn-test2",
        "sn2",
        *capacities.get("sn-test2").unwrap_or(&0),
        "http",
    )
    .await
    .unwrap();
    db.register_storage_node(
        "sn-test3",
        "sn3",
        *capacities.get("sn-test3").unwrap_or(&0),
        "http",
    )
    .await
    .unwrap();
    db.register_storage_node(
        "sn-test4",
        "sn4",
        *capacities.get("sn-test4").unwrap_or(&0),
        "http",
    )
    .await
    .unwrap();

    let client_id = db
        .create_client("test-client", TEST_BEARER_TOKEN)
        .await
        .unwrap();
    db.set_client_capabilities(
        &client_id,
        &ClientCapabilities {
            can_select_storage_node: true,
            can_read_all_metadata: false,
        },
    )
    .await
    .unwrap();

    let reader_id = db
        .create_client("test-metadata-reader", TEST_METADATA_READER_TOKEN)
        .await
        .unwrap();
    db.set_client_capabilities(
        &reader_id,
        &ClientCapabilities {
            can_select_storage_node: false,
            can_read_all_metadata: true,
        },
    )
    .await
    .unwrap();

    db.create_bucket(TEST_BUCKET_ID, &client_id, true, "private")
        .await
        .unwrap();
    db.create_bucket(TEST_PUBLIC_BUCKET_ID, &client_id, false, "public")
        .await
        .unwrap();
    db.create_bucket(TEST_INTERNAL_BUCKET_ID, &client_id, false, "internal")
        .await
        .unwrap();
}
