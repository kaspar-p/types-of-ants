use std::{path::PathBuf, sync::Arc, time::Duration};

use ant_library::sd::writer::ServiceDiscoveryWriter;

use crate::{compose::Compose, systemd::Systemd};

#[derive(Debug, Clone)]
pub struct AntHostAgentState {
    pub sd: Arc<ServiceDiscoveryWriter>,

    /// The host's systemd, `DbusSystemd`, or a stand-in in tests.
    pub systemd: Arc<dyn Systemd>,

    /// The host's docker-compose, `DockerCompose`, or a stand-in in tests.
    pub compose: Arc<dyn Compose>,

    /// Where to save temporary files or find deployment archive files, as the input.
    ///
    /// This directory belongs to the ant-host-agent process
    pub archive_root_dir: PathBuf,

    /// The destination of installation files, after unpacking.
    ///
    /// This directory DOES NOT belong to ant-host-agent, be careful with it!
    pub install_root_dir: PathBuf,

    /// Where secrets are written, one directory per service, readable only by root. Units load
    /// them with `LoadCredential=`. /etc/credstore/typesofants in prod.
    pub credstore_dir: PathBuf,

    /// Where unit files are written, /etc/systemd/system on a host.
    pub unit_dir: PathBuf,

    /// How long a deployed project with an identity waits for its certificate's files before it
    /// starts, which it doesn't without them.
    pub identity_wait: Duration,
}
