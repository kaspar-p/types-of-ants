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
    /// The installation its process runs, like "v1.1": what `current` pointed to when it started,
    /// as its `ExecStart` runs `current/run.sh`. None while nothing runs, and for a slice.
    pub running: Option<String>,
}

/// systemd, in memory, as far as the agent uses it:
/// - stopping a failed unit leaves it failed, and a reload forgets a unit only once it's stopped
///   and disabled, so a failed one stays until reset.
/// - a reload reads unit files again: a running unit whose file is gone becomes not-found, and a
///   unit file linked since is read only then.
/// - every service runs in typesofants.slice, and none starts while the slice is not-found.
/// - a restart stops the running process, then starts the installation `current` points to. One
///   that crashes on start leaves the unit failed with nothing running. A restart systemd refuses
///   leaves the running process alone.
/// - a crashing unit is restarted by `Restart=always` until it hits its start limit ("Start request
///   repeated too quickly"). Then systemd refuses to start it at all until it's reset.
#[derive(Debug)]
pub struct TestSystemd {
    /// Where services' installations are, /home/ant/service on a host.
    install_root: PathBuf,
    units: Mutex<HashMap<String, Unit>>,
    /// Installations, like "v2.1", whose process exits as soon as it starts.
    crashing: Mutex<HashSet<String>>,
    /// Units at their start limit, refused until reset.
    start_limited: Mutex<HashSet<String>>,
}

fn no_such_unit(unit: &str) -> anyhow::Error {
    anyhow::anyhow!("org.freedesktop.systemd1.NoSuchUnit: Unit {unit} not found.")
}

impl TestSystemd {
    pub fn new(install_root: PathBuf) -> Self {
        TestSystemd {
            install_root,
            units: Mutex::default(),
            crashing: Mutex::default(),
            start_limited: Mutex::default(),
        }
    }

    /// The installation a service unit's `current` points to, none for a slice or without one.
    fn current_installation(&self, unit: &str) -> Option<String> {
        let service = unit.strip_suffix(".service")?;
        let target = std::fs::canonicalize(self.install_root.join(service).join("current")).ok()?;
        Some(target.file_name()?.to_string_lossy().to_string())
    }

    /// `unit` is installed and enabled, and failed, like a service that crashed.
    pub fn fail(&self, unit: &str) {
        self.units.lock().unwrap().insert(
            unit.to_string(),
            Unit {
                enabled: true,
                loaded: true,
                active: "failed".to_string(),
                running: None,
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
                running: None,
            },
        );
    }

    /// `installation`, like "v2.1", exits every time it starts, like a version that crashes on
    /// startup. Other installations of the service start fine.
    pub fn crash_on_start(&self, installation: &str) {
        self.crashing
            .lock()
            .unwrap()
            .insert(installation.to_string());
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
                running: None,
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
            u.running = None;
        }
        Ok(())
    }

    async fn reset_failed_unit(&self, unit: &str) -> Result<(), anyhow::Error> {
        if let Some(u) = self.units.lock().unwrap().get_mut(unit) {
            if u.active == "failed" {
                u.active = "inactive".to_string();
            }
        }
        self.start_limited.lock().unwrap().remove(unit);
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
        if self.start_limited.lock().unwrap().contains(unit) {
            return Ok(Err(SystemdUnitError::UnitFailedToStart));
        }
        // The running process stops, then the installation `current` points to starts.
        let starting = self.current_installation(unit);
        if starting
            .as_ref()
            .is_some_and(|i| self.crashing.lock().unwrap().contains(i))
        {
            u.active = "failed".to_string();
            u.running = None;
            // Restart=always started it again and again, until its start limit.
            self.start_limited.lock().unwrap().insert(unit.to_string());
            return Ok(Err(SystemdUnitError::UnitFailedToStart));
        }
        u.active = "active".to_string();
        u.running = starting;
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
        let systemd = Arc::new(TestSystemd::new(install_root_dir.clone()));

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
