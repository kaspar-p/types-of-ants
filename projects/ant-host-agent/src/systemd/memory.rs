//! systemd kept in memory, for tests: units, their states and what each runs, the way the
//! routes see them, without a host's systemd. A unit runs what its service's `current` installation
//! points to, so tests can see which version started. Like ant-zookeeper's TestDns, in-memory.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Mutex,
};

use anthill_manifest::AnthillManifest;

use super::{Systemd, SystemdUnitError, SLICE_NAME};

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
    /// as its `ExecStart` runs `current/run.sh`. None while nothing runs, and for a slice or a
    /// socket.
    pub running: Option<String>,
}

/// What systemd read from a unit file, as far as the agent writes them.
#[derive(Debug, Clone, Default)]
struct UnitFile {
    /// `Type=notify`: started once its process says it's ready, failed if it never does.
    notify: bool,
    /// `Sockets=`, started before the process and handed to it.
    sockets: Vec<String>,
    /// A socket's `ListenStream=` ports.
    listen: Vec<u16>,
}

impl UnitFile {
    fn read(path: &Path) -> Self {
        let content = std::fs::read_to_string(path).unwrap_or_default();
        let mut file = UnitFile::default();
        for line in content.lines() {
            match line.split_once('=') {
                Some(("Type", t)) => file.notify = t == "notify",
                Some(("Sockets", s)) => file.sockets.extend(s.split(' ').map(String::from)),
                Some(("ListenStream", port)) => file.listen.extend(port.parse::<u16>()),
                _ => {}
            }
        }
        file
    }
}

/// What has a port open: a socket unit, or a service's process that bound it itself.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Holder {
    Socket(String),
    Process(String),
}

#[derive(Debug, Default)]
struct State {
    units: HashMap<String, Unit>,
    /// Where each unit's file was linked from.
    paths: HashMap<String, PathBuf>,
    /// The unit files as systemd last read them.
    files: HashMap<String, UnitFile>,
    /// Installations, like "v2.1", whose process exits as soon as it starts.
    crashing: HashSet<String>,
    /// Installations whose process runs but never tells systemd it's ready.
    never_ready: HashSet<String>,
    /// Units at their start limit, refused until reset.
    start_limited: HashSet<String>,
    /// Ports open on the host, and what holds each.
    held: HashMap<u16, Holder>,
    /// Ports that stopped accepting connections after they first did.
    dropped: HashSet<u16>,
}

impl State {
    fn release(&mut self, holder: &Holder) {
        let ports: Vec<u16> = self
            .held
            .iter()
            .filter(|(_, h)| *h == holder)
            .map(|(p, _)| *p)
            .collect();
        for port in ports {
            self.held.remove(&port);
            self.dropped.insert(port);
        }
    }

    /// A socket's ports, held by the service it was handed to while that runs: its process keeps
    /// the file descriptors.
    fn stop_socket(&mut self, socket: &str) {
        let handed_to = self
            .files
            .iter()
            .find(|(unit, file)| {
                file.sockets.iter().any(|s| s == socket)
                    && self.units.get(*unit).is_some_and(|u| u.running.is_some())
            })
            .map(|(unit, _)| unit.clone());
        match handed_to {
            Some(service) => {
                for h in self.held.values_mut() {
                    if *h == Holder::Socket(socket.to_string()) {
                        *h = Holder::Process(service.clone());
                    }
                }
            }
            None => self.release(&Holder::Socket(socket.to_string())),
        }
    }

    fn stop_process(&mut self, unit: &str) {
        self.release(&Holder::Process(unit.to_string()));
    }

    /// Binds a socket's ports, false when one is taken, like a process that bound it itself.
    fn start_socket(&mut self, socket: &str) -> bool {
        let Some(u) = self.units.get(socket).filter(|u| u.loaded) else {
            return false;
        };
        if u.active == "active" {
            return true;
        }
        let ports = self.files.get(socket).cloned().unwrap_or_default().listen;
        let holder = Holder::Socket(socket.to_string());
        if ports
            .iter()
            .any(|p| self.held.get(p).is_some_and(|h| *h != holder))
        {
            self.units.get_mut(socket).unwrap().active = "failed".to_string();
            return false;
        }
        for port in ports {
            self.held.insert(port, holder.clone());
        }
        self.units.get_mut(socket).unwrap().active = "active".to_string();
        true
    }

    /// The process of `installation` starting under `unit`, as the installation's anthill.json
    /// says it works: it takes the ports of the sockets it's handed, or binds them itself, and
    /// reports ready. False when it doesn't start.
    fn start_process(
        &mut self,
        unit: &str,
        installation: Option<&str>,
        dir: Option<PathBuf>,
    ) -> bool {
        let Some(installation) = installation else {
            return true;
        };
        if self.crashing.contains(installation) {
            return false;
        }
        let manifest = dir.and_then(|d| AnthillManifest::from_file(&d.join("anthill.json")).ok());
        let file = self.files.get(unit).cloned().unwrap_or_default();
        let handed: HashSet<u16> = file
            .sockets
            .iter()
            .filter(|s| self.units.get(*s).is_some_and(|u| u.active == "active"))
            .flat_map(|s| self.files.get(s).cloned().unwrap_or_default().listen)
            .collect();
        let takes_sockets = manifest.as_ref().is_some_and(|m| m.systemd.socket);
        let ports = manifest
            .as_ref()
            .map(|m| m.listen_ports())
            .unwrap_or_default();
        let binds: Vec<u16> = ports
            .into_iter()
            .filter(|p| !(takes_sockets && handed.contains(p)))
            .collect();
        // Binding a port something else has open: "Address already in use", and it exits.
        if binds.iter().any(|p| self.held.contains_key(p)) {
            return false;
        }
        let ready = !file.notify
            || (manifest.as_ref().is_some_and(|m| m.systemd.notify)
                && !self.never_ready.contains(installation));
        if !ready {
            return false;
        }
        for port in binds {
            self.held.insert(port, Holder::Process(unit.to_string()));
        }
        true
    }
}

/// systemd, in memory, as far as the agent uses it:
/// - stopping a failed unit leaves it failed, and a reload forgets a unit only once it's stopped
///   and disabled, so a failed one stays until reset.
/// - a reload reads unit files again: a running unit whose file is gone becomes not-found, and a
///   unit file linked since is read only then.
/// - every service runs in typesofants.slice, and none starts while the slice is not-found.
/// - a restart stops the running process, starts the service's `Sockets=` that aren't running,
///   then starts the installation `current` points to. One that crashes on start leaves the unit
///   failed with nothing running. A restart systemd refuses leaves the running process alone.
/// - a crashing unit is restarted by `Restart=always` until it hits its start limit ("Start request
///   repeated too quickly"). Then systemd refuses to start it at all until it's reset. With
///   `Type=notify`, a process that never reports ready fails the same way.
/// - a process works as its installation's anthill.json says: it takes the sockets it's handed
///   with `systemd.socket`, binds its ports itself without, and exits when one is taken. It reports
///   ready with `systemd.notify`.
/// - a socket holds its ports while it runs, and the service it was handed to keeps them while
///   that runs. A port nothing holds refuses connections, see `dropped`.
#[derive(Debug)]
pub struct MemorySystemd {
    /// Where services' installations are, /home/ant/service on a host.
    install_root: PathBuf,
    state: Mutex<State>,
}

fn no_such_unit(unit: &str) -> anyhow::Error {
    anyhow::anyhow!("org.freedesktop.systemd1.NoSuchUnit: Unit {unit} not found.")
}

impl MemorySystemd {
    pub fn new(install_root: PathBuf) -> Self {
        MemorySystemd {
            install_root,
            state: Mutex::default(),
        }
    }

    /// The installation a service unit's `current` points to, none for a slice or without one.
    fn current_installation(&self, unit: &str) -> Option<PathBuf> {
        let service = unit.strip_suffix(".service")?;
        std::fs::canonicalize(self.install_root.join(service).join("current")).ok()
    }

    /// `unit` is installed and enabled, and failed, like a service that crashed.
    pub fn fail(&self, unit: &str) {
        self.state.lock().unwrap().units.insert(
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
        self.state.lock().unwrap().units.insert(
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
        self.state
            .lock()
            .unwrap()
            .crashing
            .insert(installation.to_string());
    }

    /// `installation` runs but never tells systemd it's ready, like one stuck starting up.
    pub fn never_ready(&self, installation: &str) {
        self.state
            .lock()
            .unwrap()
            .never_ready
            .insert(installation.to_string());
    }

    /// The unit as systemd reports it, none once systemd has forgotten it.
    pub fn unit(&self, unit: &str) -> Option<Unit> {
        self.state.lock().unwrap().units.get(unit).cloned()
    }

    /// Something on the host accepts connections on `port`.
    pub fn listening(&self, port: u16) -> bool {
        self.state.lock().unwrap().held.contains_key(&port)
    }

    /// `port` stopped accepting connections at some moment after it first did: a client then was
    /// refused.
    pub fn dropped(&self, port: u16) -> bool {
        self.state.lock().unwrap().dropped.contains(&port)
    }
}

#[async_trait::async_trait]
impl Systemd for MemorySystemd {
    async fn enable_unit_file(&self, path: &Path) -> Result<(), anyhow::Error> {
        if !path.exists() {
            return Ok(());
        }
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let mut state = self.state.lock().unwrap();
        state.paths.insert(name.clone(), path.to_path_buf());
        if !state.units.contains_key(&name) {
            // A unit systemd never heard of is read when it's first asked for.
            state.files.insert(name.clone(), UnitFile::read(path));
        }
        state
            .units
            .entry(name)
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
        if let Some(u) = self.state.lock().unwrap().units.get_mut(unit) {
            u.enabled = false;
        }
        Ok(())
    }

    async fn stop_unit(&self, unit: &str) -> Result<(), anyhow::Error> {
        let mut state = self.state.lock().unwrap();
        if let Some(u) = state.units.get_mut(unit) {
            if u.active == "active" {
                u.active = "inactive".to_string();
            }
            u.running = None;
        } else {
            return Ok(());
        }
        if unit.ends_with(".socket") {
            state.stop_socket(unit);
        } else {
            state.stop_process(unit);
        }
        Ok(())
    }

    async fn reset_failed_unit(&self, unit: &str) -> Result<(), anyhow::Error> {
        let mut state = self.state.lock().unwrap();
        if let Some(u) = state.units.get_mut(unit) {
            if u.active == "failed" {
                u.active = "inactive".to_string();
            }
        }
        state.start_limited.remove(unit);
        Ok(())
    }

    async fn reload(&self) -> Result<(), anyhow::Error> {
        let mut state = self.state.lock().unwrap();
        let state = &mut *state;
        for (name, u) in state.units.iter_mut() {
            u.loaded = u.enabled;
            if let Some(path) = state.paths.get(name).filter(|_| u.enabled) {
                state.files.insert(name.clone(), UnitFile::read(path));
            }
        }
        state
            .units
            .retain(|_, u| u.enabled || u.active != "inactive");
        Ok(())
    }

    async fn is_active(&self, unit: &str) -> Result<bool, anyhow::Error> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .units
            .get(unit)
            .is_some_and(|u| u.active == "active"))
    }

    async fn restart_unit(
        &self,
        unit: &str,
    ) -> Result<Result<(), SystemdUnitError>, anyhow::Error> {
        let starting = self.current_installation(unit);
        let mut state = self.state.lock().unwrap();
        if unit != SLICE_NAME && state.units.get(SLICE_NAME).is_some_and(|s| !s.loaded) {
            return Err(no_such_unit(SLICE_NAME));
        }
        if !state.units.get(unit).is_some_and(|u| u.loaded) {
            return Err(no_such_unit(unit));
        }
        if state.start_limited.contains(unit) {
            return Ok(Err(SystemdUnitError::UnitFailedToStart));
        }
        // The running process stops, its sockets start, then the installation `current` points
        // to starts. A socket that can't start doesn't stop the service: it only wants it.
        state.stop_process(unit);
        state.units.get_mut(unit).unwrap().running = None;
        for socket in state.files.get(unit).cloned().unwrap_or_default().sockets {
            state.start_socket(&socket);
        }
        let installation = starting
            .as_ref()
            .and_then(|i| i.file_name())
            .map(|i| i.to_string_lossy().to_string());
        let started = state.start_process(unit, installation.as_deref(), starting);
        let u = state.units.get_mut(unit).unwrap();
        if !started {
            u.active = "failed".to_string();
            // Restart=always started it again and again, until its start limit.
            state.start_limited.insert(unit.to_string());
            return Ok(Err(SystemdUnitError::UnitFailedToStart));
        }
        u.active = "active".to_string();
        u.running = installation;
        Ok(Ok(()))
    }

    async fn queue_restart_unit(&self, unit: &str) -> Result<(), anyhow::Error> {
        // In memory, the restart has happened by the time anyone looks.
        self.restart_unit(unit).await.map(|_| ())
    }
}
