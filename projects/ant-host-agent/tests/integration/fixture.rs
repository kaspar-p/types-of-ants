use std::{
    fs::{create_dir_all, remove_dir_all},
    path::PathBuf,
    sync::Arc,
};

pub use ant_host_agent::systemd::memory::Unit;
use ant_host_agent::{
    compose::memory::MemoryCompose, make_routes, state::AntHostAgentState,
    systemd::memory::MemorySystemd,
};
use ant_library::sd::writer::ServiceDiscoveryWriter;
use ant_library_test::{axum_test_client::TestClient, consul_fixture::ConsulFixture};
use flate2::{write::GzEncoder, Compression};
use tempfile::NamedTempFile;

pub struct TestFixture {
    pub archive_root_dir: PathBuf,
    /// Kept so the agent stays up until the fixture drops.
    pub consul: ConsulFixture,
    /// The agent's own state, for what it does outside a route, like at startup.
    pub state: AntHostAgentState,

    pub test_root_dir: PathBuf,
    /// Where secrets go, /etc/credstore/typesofants in prod.
    pub credstore_dir: PathBuf,
    /// Where installations go, /home/ant/service on a host.
    pub install_root_dir: PathBuf,
    /// Where unit files go, /etc/systemd/system on a host.
    pub unit_dir: PathBuf,
    pub systemd: Arc<MemorySystemd>,
    pub compose: Arc<MemoryCompose>,
    pub client: TestClient,
}

impl Drop for TestFixture {
    fn drop(&mut self) {
        remove_dir_all(self.test_root_dir.clone()).unwrap();
    }
}

impl TestFixture {
    pub async fn new(name: &str) -> Self {
        let test_root_dir = PathBuf::from(dotenv::var("CARGO_MANIFEST_DIR").unwrap())
            .join("test-fs")
            .join(name);
        let _ = remove_dir_all(test_root_dir.clone());

        let archive_root_dir = test_root_dir.join("fs");
        create_dir_all(&archive_root_dir).unwrap();

        let install_root_dir = test_root_dir.join("service");
        create_dir_all(&install_root_dir).unwrap();

        let credstore_dir = test_root_dir.join("credstore");
        let unit_dir = test_root_dir.join("systemd");
        create_dir_all(&unit_dir).unwrap();

        let consul = ConsulFixture::new().await;
        let systemd = Arc::new(MemorySystemd::new(install_root_dir.clone()));
        let compose = Arc::new(MemoryCompose::default());

        let state = AntHostAgentState {
            sd: Arc::new(ServiceDiscoveryWriter::new(consul.port())),
            systemd: systemd.clone(),
            compose: compose.clone(),
            archive_root_dir: archive_root_dir.clone(),
            install_root_dir: install_root_dir.clone(),
            credstore_dir: credstore_dir.clone(),
            unit_dir: unit_dir.clone(),
            identity_wait: std::time::Duration::from_millis(300),
        };

        let client = TestClient::new(make_routes(state.clone()).unwrap()).await;

        TestFixture {
            client,
            systemd,
            compose,
            consul,
            state,
            test_root_dir,
            credstore_dir,
            archive_root_dir,
            install_root_dir,
            unit_dir,
        }
    }

    /// Create a tarfile from a test directory in the "archives/" directory
    pub fn make_tarfile_fixture(&self, tar_dir_name: &str) -> NamedTempFile {
        std::fs::create_dir_all(self.archive_root_dir.join("tmp")).unwrap();
        let dst = NamedTempFile::new_in(self.archive_root_dir.join("tmp")).unwrap();

        let enc_dst = GzEncoder::new(&dst, Compression::best());

        {
            let mut tarfile = tar::Builder::new(enc_dst);

            tarfile
                .append_dir_all(
                    ".",
                    PathBuf::from(dotenv::var("CARGO_MANIFEST_DIR").unwrap())
                        .join("tests")
                        .join("integration")
                        .join("archives")
                        .join(tar_dir_name),
                )
                .unwrap();

            tarfile.finish().unwrap();
        }

        dst
    }
}
