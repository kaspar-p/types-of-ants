use std::{
    collections::{HashMap, HashSet},
    fs::{create_dir_all, remove_dir_all},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use ant_host_agent::{
    make_routes,
    state::AntHostAgentState,
    systemd::{Systemd, SystemdUnitError, SLICE_NAME},
};
use ant_library::sd::writer::ServiceDiscoveryWriter;
use ant_library_test::{axum_test_client::TestClient, consul_fixture::ConsulFixture};
use flate2::{write::GzEncoder, Compression};
use tempfile::NamedTempFile;

/// A unit as systemd keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// Its unit file is linked into systemd.
    pub enabled: bool,
    /// systemd has read its unit file. Until a reload, it keeps what it read, even with the file
    /// gone or a new one linked.
    pub loaded: bool,
    /// "active", "inactive" or "failed".
    pub active: String,
}

/// systemd, in memory, as far as the agent uses it:
/// - stopping a failed unit leaves it failed, and a reload forgets a unit only once it's stopped
///   and disabled, so a failed one stays until reset.
/// - a reload reads unit files again: a running unit whose file is gone becomes not-found, and a
///   unit file linked since is read only then.
/// - every service runs in typesofants.slice, and none starts while the slice is not-found.
#[derive(Debug, Default)]
pub struct TestSystemd {
    units: Mutex<HashMap<String, Unit>>,
    /// Units whose process exits as soon as it starts.
    crashing: Mutex<HashSet<String>>,
}

fn no_such_unit(unit: &str) -> anyhow::Error {
    anyhow::anyhow!("org.freedesktop.systemd1.NoSuchUnit: Unit {unit} not found.")
}

impl TestSystemd {
    /// `unit` is installed and enabled, and failed, like a service that crashed.
    pub fn fail(&self, unit: &str) {
        self.units.lock().unwrap().insert(
            unit.to_string(),
            Unit {
                enabled: true,
                loaded: true,
                active: "failed".to_string(),
            },
        );
    }

    /// `unit` runs, but its unit file is gone, so the next reload makes it not-found.
    pub fn lose_unit_file(&self, unit: &str) {
        self.units.lock().unwrap().insert(
            unit.to_string(),
            Unit {
                enabled: false,
                loaded: true,
                active: "active".to_string(),
            },
        );
    }

    /// `unit` fails every time it starts, like a version that crashes on startup.
    pub fn crash_on_start(&self, unit: &str) {
        self.crashing.lock().unwrap().insert(unit.to_string());
    }

    /// The unit as systemd reports it, none once systemd has forgotten it.
    pub fn unit(&self, unit: &str) -> Option<Unit> {
        self.units.lock().unwrap().get(unit).cloned()
    }
}

#[async_trait::async_trait]
impl Systemd for TestSystemd {
    async fn enable_unit_file(&self, path: &Path) -> Result<(), anyhow::Error> {
        if !path.exists() {
            return Ok(());
        }
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        self.units
            .lock()
            .unwrap()
            .entry(name)
            // A unit systemd never heard of is read when it's first asked for.
            .or_insert(Unit {
                enabled: false,
                loaded: true,
                active: "inactive".to_string(),
            })
            .enabled = true;
        Ok(())
    }

    async fn disable_unit_file(&self, unit: &str) -> Result<(), anyhow::Error> {
        if let Some(u) = self.units.lock().unwrap().get_mut(unit) {
            u.enabled = false;
        }
        Ok(())
    }

    async fn stop_unit(&self, unit: &str) -> Result<(), anyhow::Error> {
        if let Some(u) = self.units.lock().unwrap().get_mut(unit) {
            if u.active == "active" {
                u.active = "inactive".to_string();
            }
        }
        Ok(())
    }

    async fn reset_failed_unit(&self, unit: &str) -> Result<(), anyhow::Error> {
        if let Some(u) = self.units.lock().unwrap().get_mut(unit) {
            if u.active == "failed" {
                u.active = "inactive".to_string();
            }
        }
        Ok(())
    }

    async fn reload(&self) -> Result<(), anyhow::Error> {
        let mut units = self.units.lock().unwrap();
        for u in units.values_mut() {
            u.loaded = u.enabled;
        }
        units.retain(|_, u| u.enabled || u.active != "inactive");
        Ok(())
    }

    async fn is_active(&self, unit: &str) -> Result<bool, anyhow::Error> {
        Ok(self
            .units
            .lock()
            .unwrap()
            .get(unit)
            .is_some_and(|u| u.active == "active"))
    }

    async fn restart_unit(
        &self,
        unit: &str,
    ) -> Result<Result<(), SystemdUnitError>, anyhow::Error> {
        let mut units = self.units.lock().unwrap();
        if unit != SLICE_NAME && units.get(SLICE_NAME).is_some_and(|s| !s.loaded) {
            return Err(no_such_unit(SLICE_NAME));
        }
        let Some(u) = units.get_mut(unit).filter(|u| u.loaded) else {
            return Err(no_such_unit(unit));
        };
        if self.crashing.lock().unwrap().contains(unit) {
            u.active = "failed".to_string();
            return Ok(Err(SystemdUnitError::UnitFailedToStart));
        }
        u.active = "active".to_string();
        Ok(Ok(()))
    }
}

pub struct TestFixture {
    pub archive_root_dir: PathBuf,
    consul: ConsulFixture,

    pub test_root_dir: PathBuf,
    /// Where secrets go, /etc/credstore/typesofants in prod.
    pub credstore_dir: PathBuf,
    pub systemd: Arc<TestSystemd>,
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
        let systemd = Arc::new(TestSystemd::default());

        let state = AntHostAgentState {
            sd: Arc::new(ServiceDiscoveryWriter::new(consul.port())),
            systemd: systemd.clone(),
            archive_root_dir: archive_root_dir.clone(),
            install_root_dir: install_root_dir.clone(),
            credstore_dir: credstore_dir.clone(),
            unit_dir: unit_dir.clone(),
        };

        let client = TestClient::new(make_routes(state.clone()).unwrap()).await;

        TestFixture {
            client,
            systemd,
            consul,
            test_root_dir,
            credstore_dir,
            archive_root_dir,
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
