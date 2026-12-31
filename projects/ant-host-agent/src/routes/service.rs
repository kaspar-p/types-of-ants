use ant_library::headers::{XAntServiceIdHeader, XAntVersionHeader};
use anthill_manifest::{AnthillBuild, AnthillManifest};
use anyhow::Context;
use flate2::read::GzDecoder;
use handlebars::{no_escape, Handlebars};
use humansize::DECIMAL;
use std::{
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::TempDir;
use tokio_util::codec;

use ant_library::routes::Routes;
use axum::{
    extract::{DefaultBodyLimit, Multipart, Query, State},
    response::IntoResponse,
    routing::{delete, get, post},
    Json,
};
use axum_extra::TypedHeader;
use futures_util::stream::StreamExt;
use hyper::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::{fs::File, io::AsyncWriteExt};
use tracing::{debug, error, info, instrument, warn};

use std::default::Default;

use ant_library::identity::{
    identity_unit, AGENT_SOCKET, CERTIFICATE_FILE, KEY_FILE, MACHINE_SERVICE_ID,
    NOTARY_AGENT_SERVICE_ID, ROOTS_FILE, TLS_DIR_VAR,
};

use crate::{
    err::AntHostAgentError,
    installation::{restore_symlink, run_again, symlink, AGENT_SERVICE_ID},
    state::AntHostAgentState,
    systemd::{rollback::ROLLBACK_UNIT, slice::SLICE_NAME, Systemd, SystemdUnitError},
};

fn unit_name(service_id: &str) -> String {
    format!("{service_id}.service")
}

/// ant-bouncer's unit, serving mutual TLS in front of the service's program.
fn bouncer_unit_name(service_id: &str) -> String {
    format!("{service_id}-bouncer.service")
}

fn socket_name(service_id: &str) -> String {
    format!("{service_id}.socket")
}

/// The directory holding everything a service is given in confidence: its secrets, its identity's
/// files and their config.
pub(crate) fn service_credstore_dir(credstore_dir: &Path, service_id: &str) -> PathBuf {
    credstore_dir.join(service_id)
}

/// The directory a service's identity's files are in, beside its secrets.
fn tls_dir(credstore_dir: &Path, service_id: &str) -> PathBuf {
    service_credstore_dir(credstore_dir, service_id).join("tls")
}

/// The path unit watching a service's certificate, and the unit it starts to reload the service.
fn reload_path_name(service_id: &str) -> String {
    format!("{service_id}-reload.path")
}

fn reload_unit_name(service_id: &str) -> String {
    format!("{service_id}-reload.service")
}

/// Where a program that lists each caller it admits, like Prometheus, finds their names.
const TLS_CALLERS_VAR: &str = "TYPESOFANTS_TLS_CALLERS";

/// Where spiffe-helper writes a service's files, one at a time, for ant-identity to publish.
fn issued_dir(credstore_dir: &Path, service_id: &str) -> PathBuf {
    service_credstore_dir(credstore_dir, service_id).join("issued")
}

/// spiffe-helper's config for a service's identity.
fn identity_config_path(credstore_dir: &Path, service_id: &str) -> PathBuf {
    service_credstore_dir(credstore_dir, service_id).join("identity.conf")
}

/// Service IDs and versions become file names, directory names and systemd unit names, so they
/// must not be able to point anywhere else, like "../escaped" or "x/../../etc".
pub(crate) fn validate_path_component(field: &str, value: &str) -> Result<(), AntHostAgentError> {
    if !ant_library::path_component::is_path_component(value) {
        return Err(AntHostAgentError::validation_msg(&format!(
            "Invalid {field} [{value}], must only contain [A-Za-z0-9._-] and not '..'"
        )));
    }

    Ok(())
}

#[derive(Serialize, Deserialize)]
pub struct EnableServiceRequest {
    pub service_id: String,

    pub version: String,
}

/// Every project has the same-looking systemd file. It delegates to the relevant version by
/// resolving through symlinks in the ExecStart declaration. Each of the manifest's `secrets` is
/// loaded from the credstore by systemd, visible only to this unit while it runs. A webservice
/// takes its ports from `{service_id}.socket`, and is started once it says it's ready. A project
/// with an identity finds its certificate's files at TYPESOFANTS_TLS_DIR.
fn systemd_unit_file_content(
    service_id: &str,
    webservice: bool,
    secrets: &[&str],
    identity: Option<&UnitIdentity>,
    credstore_dir: &Path,
) -> String {
    let credentials: String = secrets
        .iter()
        .map(|name| {
            let file = ant_library::secret::file_name(name);
            format!(
                "LoadCredential={file}:{}\n",
                service_credstore_dir(credstore_dir, service_id)
                    .join(&file)
                    .display()
            )
        })
        .collect();

    // The agent can't roll itself back from a version that doesn't start: systemd runs the last
    // one that did.
    let on_failure = match service_id {
        AGENT_SERVICE_ID => format!("OnFailure={ROLLBACK_UNIT}\n"),
        _ => String::new(),
    };

    let (service_type, sockets) = if webservice {
        ("notify", format!("Sockets={}\n", socket_name(service_id)))
    } else {
        ("simple", String::new())
    };

    let environment: String = unit_environment(service_id, identity, credstore_dir)
        .iter()
        .map(|(name, value)| format!("Environment={name}={value}\n"))
        .collect();
    let reload = match identity.and_then(|i| i.reload.as_ref()) {
        Some(script) => format!("ExecReload=/home/ant/service/{service_id}/current/{script}\n"),
        None => String::new(),
    };

    // Stopping signals the program alone, run.sh having exec'd it: a program with children, like
    // ant-lumberjack's consul-template and Vector, stops them in its own order. systemd kills
    // whatever it leaves.
    format!(
        "[Unit]
Description={service_id}
{on_failure}
[Service]
Type={service_type}
{sockets}EnvironmentFile=/home/ant/service/{service_id}/current/.env
{credentials}{environment}ExecStart=/home/ant/service/{service_id}/current/run.sh
{reload}WorkingDirectory=/home/ant/service/{service_id}/current
Slice={SLICE_NAME}
Restart=always
KillMode=mixed

[Install]
WantedBy=multi-user.target
"
    )
}

/// The `Environment=` a service's unit sets, in order, `%n` being the unit's name.
fn unit_environment(
    service_id: &str,
    identity: Option<&UnitIdentity>,
    credstore_dir: &Path,
) -> Vec<(String, String)> {
    let mut environment = vec![(
        "TYPESOFANTS_SECRET_DIR".to_string(),
        "/run/credentials/%n".to_string(),
    )];
    if let Some(identity) = identity {
        environment.push((
            TLS_DIR_VAR.to_string(),
            tls_dir(credstore_dir, service_id).display().to_string(),
        ));
        if !identity.callers.is_empty() {
            environment.push((TLS_CALLERS_VAR.to_string(), identity.callers.join(",")));
        }
    }
    environment
}

/// What a service's unit says about its identity, from its anthill.json's `tls`.
struct UnitIdentity {
    /// Each name its callers admit in its role that can be listed: `user.*` lists none. Then
    /// `agent`, the host's agent, which reads what the service serves each minute
    /// (`certificates.rs`).
    callers: Vec<String>,
    /// Its `tls.reload` script.
    reload: Option<String>,
}

impl UnitIdentity {
    fn new(tls: &anthill_manifest::AnthillTls, role: &str, agent: Option<String>) -> Self {
        let mut callers: Vec<String> = tls
            .callers
            .iter()
            .filter_map(|entry| ant_library::tls::names(entry, role))
            .flatten()
            .collect();
        if tls.serves() {
            callers.extend(agent);
        }
        UnitIdentity {
            callers,
            reload: tls.reload.clone(),
        }
    }
}

/// Watches the generation ant-identity names, renamed over once a new certificate's files are
/// all published, and reloads the service when it changes.
fn reload_path_file_content(service_id: &str, tls_dir: &Path) -> String {
    format!(
        "[Unit]
Description={service_id}'s certificate, read again when it changes

[Path]
PathChanged={}
Unit={}

[Install]
WantedBy=paths.target
",
        tls_dir.join(ant_library::tls::GENERATION_FILE).display(),
        reload_unit_name(service_id)
    )
}

/// Reloads the service, only while it runs: its `ExecReload` is its `tls.reload` script.
fn reload_unit_file_content(service_id: &str) -> String {
    format!(
        "[Unit]
Description=Has {service_id} read its certificate again

[Service]
Type=oneshot
ExecStart=systemctl try-reload-or-restart {}
",
        unit_name(service_id)
    )
}

/// Stops and removes a service's reload units. Already gone is fine.
async fn remove_reload_units(
    systemd: &dyn Systemd,
    unit_dir: &Path,
    service_id: &str,
) -> Result<(), anyhow::Error> {
    for unit in [reload_path_name(service_id), reload_unit_name(service_id)] {
        systemd.disable_unit_file(&unit).await?;
        systemd.stop_unit(&unit).await?;
        systemd.reset_failed_unit(&unit).await?;
        remove_unit_file(&unit_dir.join(&unit))?;
    }
    Ok(())
}

/// spiffe-helper's config: it asks the host's agent for the identity unit's certificate, and
/// writes it, its key and the roots into `issued`, again before each expires, one file at a
/// time. Then it runs ant-identity, which publishes them into the service's `tls/` directory
/// together, or signals it if it's still running.
fn identity_config_content(issued: &Path, tls_dir: &Path, publisher: &Path) -> String {
    format!(
        r#"agent_address = "{AGENT_SOCKET}"
cert_dir = "{}"
svid_file_name = "{CERTIFICATE_FILE}"
svid_key_file_name = "{KEY_FILE}"
svid_bundle_file_name = "{ROOTS_FILE}"
daemon_mode = true
cmd = "{}"
cmd_args = "{} {}"
renew_signal = "SIGUSR1"
"#,
        issued.display(),
        publisher.display(),
        issued.display(),
        tls_dir.display()
    )
}

/// The identity unit beside a service's, which ant-notary issues the service's certificate to,
/// by its unit name. It runs on its own: the service starts from the files whatever the renewer
/// is doing, and a crashing service doesn't stop renewal.
fn identity_unit_file_content(service_id: &str, helper: &Path, config: &Path) -> String {
    format!(
        "[Unit]
Description={service_id}'s certificate
After={NOTARY_AGENT_SERVICE_ID}.service

[Service]
Type=simple
ExecStart={} -config {}
Slice={SLICE_NAME}
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
",
        helper.display(),
        config.display()
    )
}

/// Stops and removes a service's identity unit. Already gone is fine.
async fn remove_identity_unit(
    systemd: &dyn Systemd,
    unit_dir: &Path,
    service_id: &str,
) -> Result<(), anyhow::Error> {
    let unit = identity_unit(service_id);
    systemd.disable_unit_file(&unit).await?;
    systemd.stop_unit(&unit).await?;
    systemd.reset_failed_unit(&unit).await?;
    remove_unit_file(&unit_dir.join(&unit))
}

/// Writes a service's identity unit and spiffe-helper's config for it: whether systemd must
/// reload, and whether the unit must start again, being new, changed or stopped.
async fn write_identity(
    systemd: &dyn Systemd,
    service_id: &str,
    credstore_dir: &Path,
    install_root_dir: &Path,
    unit_dir: &Path,
) -> Result<(bool, bool), anyhow::Error> {
    let tls_dir = tls_dir(credstore_dir, service_id);
    let issued = issued_dir(credstore_dir, service_id);
    for dir in [&tls_dir, &issued] {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    // Shipped with the agent, which writes the config naming it, like ant-bouncer.
    let publisher = install_root_dir
        .join(AGENT_SERVICE_ID)
        .join("current")
        .join("ant-identity");
    let config = identity_config_path(credstore_dir, service_id);
    let config_changed = write_unit_file(
        &config,
        &identity_config_content(&issued, &tls_dir, &publisher),
    )?;
    let helper = install_root_dir
        .join(NOTARY_AGENT_SERVICE_ID)
        .join("current")
        .join("spiffe-helper");
    let identity_path = unit_dir.join(identity_unit(service_id));
    let content = identity_unit_file_content(service_id, &helper, &config);
    let changed = write_unit_file(&identity_path, &content)?;
    if changed {
        info!(
            "The identity unit {} didn't exist or was outdated",
            identity_path.display()
        );
        systemd.enable_unit_file(&identity_path).await?;
    }
    let start = config_changed || changed || !systemd.is_active(&identity_unit(service_id)).await?;
    Ok((changed, start))
}

/// The agent's own certificate, `machine.<host>`, which it serves only mutual TLS with. Its
/// identity unit is written here rather than by a deploy, since a host's first agent is installed
/// by hand, beside ant-notary-agent (docs/libre-notes.md). It waits for the files as long as
/// they take: ant-notary-agent not yet joined, the agent has nothing it may serve.
pub async fn own_identity(
    state: &AntHostAgentState,
) -> Result<ant_library::tls::Files, anyhow::Error> {
    let (changed, start) = write_identity(
        state.systemd.as_ref(),
        AGENT_SERVICE_ID,
        &state.credstore_dir,
        &state.install_root_dir,
        &state.unit_dir,
    )
    .await?;
    if changed {
        state.systemd.reload().await?;
    }
    let unit = identity_unit(AGENT_SERVICE_ID);
    if start {
        if let Err(e) = state.systemd.restart_unit(&unit).await? {
            // Restart=always starts it again, once ant-notary-agent is there.
            warn!("ANT-ERR-221: {unit} didn't start: {e:?}");
        }
    }
    while !identity_written(
        &state.credstore_dir,
        AGENT_SERVICE_ID,
        Duration::from_secs(60),
    )
    .await
    {
        warn!(
            "ANT-ERR-220: no certificate from {unit} yet, serving nothing until ant-notary-agent \
             is installed and joined (ah tool notary join)"
        );
    }
    Ok(ant_library::tls::Files::new(tls_dir(
        &state.credstore_dir,
        AGENT_SERVICE_ID,
    )))
}

/// Waits for ant-identity to publish the identity's files, false when they didn't come in `wait`.
async fn identity_written(credstore_dir: &Path, service_id: &str, wait: Duration) -> bool {
    let files = ant_library::tls::Files::new(tls_dir(credstore_dir, service_id));
    let deadline = tokio::time::Instant::now() + wait;
    while !files.published() {
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    true
}

/// ant-bouncer in the service's installation, which reads its anthill.json there, serving as its
/// identity. Part of the service's unit: it stops and restarts with it, so it reads each version's
/// anthill.json. ant-bouncer ships with the agent.
fn bouncer_unit_file_content(service_id: &str, install_root_dir: &Path, tls_dir: &Path) -> String {
    let current = install_root_dir.join(service_id).join("current");
    format!(
        "[Unit]
Description={service_id}'s mutual TLS, in front of its program
PartOf={}

[Service]
Type=simple
EnvironmentFile={}
Environment={TLS_DIR_VAR}={}
ExecStart={}
WorkingDirectory={}
Slice={SLICE_NAME}
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
",
        unit_name(service_id),
        current.join(".env").display(),
        tls_dir.display(),
        install_root_dir
            .join(AGENT_SERVICE_ID)
            .join("current")
            .join("ant-bouncer")
            .display(),
        current.display(),
    )
}

/// Stops and removes a service's ant-bouncer. Already gone is fine.
async fn remove_bouncer_unit(
    systemd: &dyn Systemd,
    unit_dir: &Path,
    service_id: &str,
) -> Result<(), anyhow::Error> {
    let unit = bouncer_unit_name(service_id);
    systemd.disable_unit_file(&unit).await?;
    systemd.stop_unit(&unit).await?;
    systemd.reset_failed_unit(&unit).await?;
    remove_unit_file(&unit_dir.join(&unit))
}

/// The socket holding every port the project listens on, across its process's restarts.
fn socket_unit_file_content(service_id: &str, ports: &[u16]) -> String {
    let listen: String = ports
        .iter()
        .map(|port| format!("ListenStream={port}\n"))
        .collect();
    format!(
        "[Unit]
Description={service_id}'s ports

[Socket]
{listen}
[Install]
WantedBy=sockets.target
"
    )
}

fn unit_path(unit_dir: &Path, service_id: &str) -> PathBuf {
    unit_dir.join(unit_name(service_id))
}

fn socket_path(unit_dir: &Path, service_id: &str) -> PathBuf {
    unit_dir.join(socket_name(service_id))
}

/// Stops and removes a service's socket, so nothing listens for it and no connection starts it
/// again. Already gone is fine.
async fn remove_socket(
    systemd: &dyn Systemd,
    unit_dir: &Path,
    service_id: &str,
) -> Result<(), anyhow::Error> {
    let socket = socket_name(service_id);
    systemd.disable_unit_file(&socket).await?;
    systemd.stop_unit(&socket).await?;
    systemd.reset_failed_unit(&socket).await?;
    remove_unit_file(&socket_path(unit_dir, service_id))
}

/// Remove a service's unit file, so nothing can start it again. Already gone is fine.
fn remove_unit_file(unit_path: &Path) -> Result<(), anyhow::Error> {
    match std::fs::remove_file(unit_path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("remove {}", unit_path.display())),
    }
}

/// Write `content` as a regular unit file, returning whether anything changed. A symlink is always
/// replaced: units used to link into one version's directory, which eviction deletes.
fn write_unit_file(unit_path: &Path, content: &str) -> Result<bool, anyhow::Error> {
    match std::fs::symlink_metadata(unit_path) {
        Ok(metadata) if metadata.is_symlink() => {
            info!("Replacing symlinked unit {}", unit_path.display());
            std::fs::remove_file(unit_path).context("remove symlinked unit")?;
        }
        Ok(_) => {
            if std::fs::read_to_string(unit_path).context("read systemd unit")? == content {
                return Ok(false);
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e).context("stat systemd unit"),
    }

    std::fs::write(unit_path, content).context("write systemd")?;
    Ok(true)
}

/// What `ensure_systemd` left: whether any of the service's units changed, and the environment
/// its unit's process gets, as Compose must get it to see the containers the same way.
struct Ensured {
    changed: bool,
    environment: Vec<(String, String)>,
}

/// Creates a global systemd unit file for this service, the ExecStart of which points to
/// the symlinked "current" directory, which can switch per version.
#[instrument(skip(manifest))]
async fn ensure_systemd(
    systemd: &dyn Systemd,
    service_id: &str,
    manifest: &AnthillManifest,
    install_dir: &Path,
    credstore_dir: &Path,
    install_root_dir: &Path,
    unit_dir: &Path,
) -> Result<Ensured, anyhow::Error> {
    // The identity unit starts before the service does, to write the files it starts with.
    let identity = manifest.tls.is_some();
    let (mut changed, start_identity) = if identity {
        write_identity(
            systemd,
            service_id,
            credstore_dir,
            install_root_dir,
            unit_dir,
        )
        .await?
    } else if unit_dir.join(identity_unit(service_id)).exists() {
        info!("{service_id} has no identity, removing its identity unit");
        remove_identity_unit(systemd, unit_dir, service_id).await?;
        (true, false)
    } else {
        (false, false)
    };

    let socket_path = socket_path(unit_dir, service_id);
    if manifest.is_webservice() {
        let content = socket_unit_file_content(service_id, &manifest.listen_ports());
        if write_unit_file(&socket_path, &content)? {
            info!(
                "The socket {} didn't exist or was outdated",
                socket_path.display()
            );
            // The restart starts it again with its new ports. The running process keeps the old
            // ones until it stops.
            systemd.stop_unit(&socket_name(service_id)).await?;
            systemd.enable_unit_file(&socket_path).await?;
            changed = true;
        }
    } else if socket_path.exists() {
        info!("{service_id} binds its ports itself, removing its socket");
        remove_socket(systemd, unit_dir, service_id).await?;
        changed = true;
    }

    let unit_identity = match &manifest.tls {
        Some(tls) => {
            let role = crate::consul::role_for(manifest, install_dir)?;
            // None before the agent has its own certificate, as on a new host.
            let agent = ant_library::tls::Files::new(tls_dir(credstore_dir, MACHINE_SERVICE_ID))
                .name()
                .ok();
            Some(UnitIdentity::new(tls, &role.to_string(), agent))
        }
        None => None,
    };
    let reload_path = unit_dir.join(reload_path_name(service_id));
    let mut start_reload = false;
    if unit_identity.as_ref().is_some_and(|i| i.reload.is_some()) {
        let tls_dir = tls_dir(credstore_dir, service_id);
        let unit = unit_dir.join(reload_unit_name(service_id));
        if write_unit_file(&unit, &reload_unit_file_content(service_id))? {
            changed = true;
        }
        if write_unit_file(
            &reload_path,
            &reload_path_file_content(service_id, &tls_dir),
        )? {
            info!(
                "The reload {} didn't exist or was outdated",
                reload_path.display()
            );
            systemd.enable_unit_file(&reload_path).await?;
            changed = true;
            start_reload = true;
        }
        start_reload = start_reload || !systemd.is_active(&reload_path_name(service_id)).await?;
    } else if reload_path.exists() {
        info!("{service_id} reads its certificate by itself, removing its reload");
        remove_reload_units(systemd, unit_dir, service_id).await?;
        changed = true;
    }

    let unit_path = unit_path(unit_dir, service_id);
    let secrets: Vec<&str> = manifest.secrets.iter().map(|s| s.name.as_str()).collect();
    let content = systemd_unit_file_content(
        service_id,
        manifest.is_webservice(),
        &secrets,
        unit_identity.as_ref(),
        credstore_dir,
    );
    if write_unit_file(&unit_path, &content)? {
        info!(
            "The systemd file {} didn't exist or was outdated",
            unit_path.display()
        );
        systemd.enable_unit_file(&unit_path).await?;
        changed = true;
    }

    let bouncer_path = unit_dir.join(bouncer_unit_name(service_id));
    let mut start_bouncer = false;
    if manifest.ports.as_ref().is_some_and(|p| p.bouncer.is_some()) {
        let content = bouncer_unit_file_content(
            service_id,
            install_root_dir,
            &tls_dir(credstore_dir, service_id),
        );
        if write_unit_file(&bouncer_path, &content)? {
            info!(
                "The bouncer {} didn't exist or was outdated",
                bouncer_path.display()
            );
            systemd.enable_unit_file(&bouncer_path).await?;
            changed = true;
            start_bouncer = true;
        }
        start_bouncer = start_bouncer || !systemd.is_active(&bouncer_unit_name(service_id)).await?;
    } else if bouncer_path.exists() {
        info!("{service_id} has no bouncer, removing its bouncer");
        remove_bouncer_unit(systemd, unit_dir, service_id).await?;
        changed = true;
    }

    if changed {
        systemd.reload().await?;
    } else {
        info!("The systemd files were healthy, skipping.");
    }

    if start_identity {
        let unit = identity_unit(service_id);
        if let Err(e) = systemd.restart_unit(&unit).await? {
            anyhow::bail!("{unit} didn't start: {e:?}");
        }
    }
    if start_reload {
        let unit = reload_path_name(service_id);
        if let Err(e) = systemd.restart_unit(&unit).await? {
            anyhow::bail!("{unit} didn't start: {e:?}");
        }
    }
    if start_bouncer {
        let unit = bouncer_unit_name(service_id);
        if let Err(e) = systemd.restart_unit(&unit).await? {
            anyhow::bail!("{unit} didn't start: {e:?}");
        }
    }

    let unit = unit_name(service_id);
    let mut environment: Vec<(String, String)> =
        ant_library::env::env_vars_to_map(&install_dir.join(".env"))?
            .into_iter()
            .collect();
    environment.extend(
        unit_environment(service_id, unit_identity.as_ref(), credstore_dir)
            .into_iter()
            .map(|(name, value)| (name, value.replace("%n", &unit))),
    );
    Ok(Ensured {
        changed,
        environment,
    })
}

/// A route to enable a systemd service. This is _fast_, and can be used to switch between versions quickly.
///
/// It requires that a service be _installed_ first on the host, done with the "POST /service-installation" endpoint.
async fn enable_service(
    State(state): State<AntHostAgentState>,
    Json(req): Json<EnableServiceRequest>,
) -> Result<impl IntoResponse, AntHostAgentError> {
    validate_path_component("service_id", &req.service_id)?;
    validate_path_component("version", &req.version)?;

    let unit_name = unit_name(&req.service_id);

    let previous_dir = state
        .install_root_dir
        .join(&req.service_id)
        .join("previous");
    let current_dir = state.install_root_dir.join(&req.service_id).join("current");

    let active_version_dir: Option<PathBuf> = if std::fs::exists(&current_dir)? {
        let active_version_dir =
            std::fs::canonicalize(&current_dir).context("resolve current symlink")?;
        info!("current -> {}", active_version_dir.display());
        Some(active_version_dir)
    } else {
        None
    };

    let incoming_version_dir = resolve_latest_versioned_install_dir(
        &state.install_root_dir,
        &req.service_id,
        &req.version,
    )?
    .ok_or(AntHostAgentError::validation_msg(
        "No installation directories can be found, did you install first?",
    ))?;

    let previous_version_dir = std::fs::canonicalize(&previous_dir).ok();
    let manifest = AnthillManifest::from_file(&incoming_version_dir.join("anthill.json"))?;

    if let Some(active_version_dir) = &active_version_dir {
        info!("Symlinking new previous");
        symlink(&previous_dir, active_version_dir).context("symlink previous")?;
    }
    info!("Symlinking new current...");
    symlink(&current_dir, &incoming_version_dir).context("symlink current")?;

    let ensured = match ensure_systemd(
        state.systemd.as_ref(),
        &req.service_id,
        &manifest,
        &incoming_version_dir,
        &state.credstore_dir,
        &state.install_root_dir,
        &state.unit_dir,
    )
    .await
    .context("ensure systemd")
    {
        // A project with an identity starts only once it has its certificate, which it serves
        // and dials with. Without it, it's a version that didn't start.
        Ok(_)
            if manifest.tls.is_some()
                && !identity_written(
                    &state.credstore_dir,
                    &req.service_id,
                    state.identity_wait,
                )
                .await =>
        {
            warn!(
                "ANT-ERR-217: {}'s identity unit wrote no certificate in {:?}",
                req.service_id, state.identity_wait
            );
            Ok(None)
        }
        other => other.map(Some),
    };
    // A Docker project whose units are the same keeps its unit's process, the version before's
    // `compose up`: Compose recreates only the containers this version changed, so a database
    // whose version changes only its hand or its migrations keeps running.
    let mut brought_up = false;
    let started = match ensured {
        Ok(Some(_)) if req.service_id == AGENT_SERVICE_ID => {
            // Waiting on its own restart would wait on the process systemd stops: this one. Its
            // drain answers this request first, and the new agent reports what runs.
            state.systemd.queue_restart_unit(&unit_name).await?;
            return Ok((StatusCode::ACCEPTED, "Agent restarting."));
        }
        Ok(Some(ensured))
            if matches!(manifest.build, AnthillBuild::Docker)
                && !ensured.changed
                && state.systemd.is_active(&unit_name).await? =>
        {
            brought_up = true;
            Ok(bring_up(
                state.compose.as_ref(),
                &req.service_id,
                &incoming_version_dir,
                &ensured.environment,
            )
            .await)
        }
        Ok(Some(_)) => {
            info!("Starting service...");
            bounce(state.systemd.as_ref(), &unit_name).await
        }
        Ok(None) => Ok(false),
        Err(e) => Err(e.into()),
    };
    if !matches!(started, Ok(true)) {
        // Left on the new version, `current` would start it on the next restart, a reboot too.
        warn!(
            "{} didn't start, restoring current and previous",
            req.service_id
        );
        restore_symlink(&previous_dir, previous_version_dir.as_deref())?;
        // The units were written for the new version, which may take a socket or report ready
        // where the version before doesn't.
        let mut active_environment = None;
        if let Some(active) = &active_version_dir {
            let manifest = AnthillManifest::from_file(&active.join("anthill.json"))?;
            let ensured = ensure_systemd(
                state.systemd.as_ref(),
                &req.service_id,
                &manifest,
                active,
                &state.credstore_dir,
                &state.install_root_dir,
                &state.unit_dir,
            )
            .await
            .context("restore the version before's units")?;
            active_environment = Some(ensured.environment);
        }
        match &active_version_dir {
            // A version that crashed on start stopped the one before it. One systemd refused to
            // start never stopped it, and it's still running.
            Some(active) if !state.systemd.is_active(&unit_name).await? => {
                info!("Starting the version before again...");
                if !run_again(state.systemd.as_ref(), &unit_name, &current_dir, active).await? {
                    error!(
                        "ANT-ERR-172: {} failed to start, and so did the version before it",
                        req.service_id
                    );
                }
            }
            active => {
                restore_symlink(&current_dir, active.as_deref())?;
                // Its containers are this version's, unhealthy: back to the version before's.
                if let (true, Some(active), Some(environment)) =
                    (brought_up, active, &active_environment)
                {
                    info!("Bringing the version before's containers up again...");
                    if !bring_up(state.compose.as_ref(), &req.service_id, active, environment).await
                    {
                        error!(
                            "ANT-ERR-235: {}'s containers didn't come up, and neither did the \
                             version before's",
                            req.service_id
                        );
                    }
                }
            }
        }
    }
    if !started? {
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, "Service failed to start."));
    }
    // The new version is running, so older installations can go.
    crate::eviction::evict(&state, &req.service_id).await;

    let mut attempts = 0;
    let mut healthy = state.sd.healthy().await;
    while !healthy && attempts < 100 {
        info!("Checking consul health...");
        tokio::time::sleep(Duration::from_millis(100)).await;
        healthy = state.sd.healthy().await;
        attempts += 1
    }

    if healthy {
        crate::consul::register(&state, &req.service_id, &manifest, &current_dir).await?;
    } else {
        error!("Failed to wait for Consul's health, skipping registration!");
    }

    Ok((StatusCode::OK, "Service enabled."))
}

/// Brings a Docker project's containers up to `installation`, false when they didn't come up.
async fn bring_up(
    compose: &dyn crate::compose::Compose,
    service_id: &str,
    installation: &Path,
    environment: &[(String, String)],
) -> bool {
    match compose.up(service_id, installation, environment).await {
        Ok(()) => true,
        Err(e) => {
            warn!("ANT-ERR-234: {service_id}'s containers didn't come up: {e:#}");
            false
        }
    }
}

/// Restart a unit and wait until it's running, false when it failed to start. Enable bounces after
/// switching `current`, `/service/bounce` without switching.
async fn bounce(systemd: &dyn Systemd, unit_name: &str) -> Result<bool, AntHostAgentError> {
    match systemd.restart_unit(unit_name).await? {
        Ok(_) => Ok(true),
        Err(SystemdUnitError::UnitTookTooLongToStart)
        | Err(SystemdUnitError::UnitFailedToStart) => Ok(false),
        Err(SystemdUnitError::UnrecognizedState(loaded, active)) => {
            Err(AntHostAgentError::InternalServerError(
                "ANT-ERR-114",
                Some(anyhow::Error::msg(format!(
                    "Unrecognized state, loaded: {loaded}, active: {active}"
                ))),
            ))
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct BounceServiceRequest {
    pub service_id: String,
}

/// Restart an installed service as it is, without promoting a version: `current` and `previous`
/// stay. The unit loads its credentials again on start, so this is how a pushed secret applies.
async fn bounce_service(
    State(state): State<AntHostAgentState>,
    Json(req): Json<BounceServiceRequest>,
) -> Result<impl IntoResponse, AntHostAgentError> {
    validate_path_component("service_id", &req.service_id)?;

    let current = state.install_root_dir.join(&req.service_id).join("current");
    if std::fs::symlink_metadata(&current).is_err() {
        return Ok((StatusCode::NOT_FOUND, "Service is not installed."));
    }

    info!("Bouncing {}...", req.service_id);
    if !bounce(state.systemd.as_ref(), &unit_name(&req.service_id)).await? {
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, "Service failed to start."));
    }
    Ok((StatusCode::OK, "Service bounced."))
}

#[derive(Serialize, Deserialize)]
pub struct InstallServiceRequest {
    pub service_id: String,

    /// The unique version ID of the software, corresponds to a path on the host. Reinstalling the same
    /// version multiple times is still fine, but there may be files in the 'cwd' that the process doesn't
    /// expect.
    pub version: String,
}

fn deployment_file_name(service_id: &str, version: &str) -> String {
    format!("deployment.{service_id}.{version}.tar.gz")
}

fn versioned_install_dir(
    install_root: &PathBuf,
    service_id: &str,
    version: &str,
) -> Result<PathBuf, anyhow::Error> {
    let base_dir = install_root.join(service_id);

    let mut attempt = 1;

    loop {
        let candidate = base_dir.join(format!("{version}.{attempt}"));
        if !std::fs::exists(&candidate)? {
            return Ok(candidate);
        } else {
            attempt += 1
        }
    }
}

fn resolve_latest_versioned_install_dir(
    install_root: &PathBuf,
    service_id: &str,
    version: &str,
) -> Result<Option<PathBuf>, anyhow::Error> {
    let base_dir = install_root.join(service_id);
    if !std::fs::exists(&base_dir)? {
        return Ok(None);
    }

    let mut latest: Option<(i32, PathBuf)> = None;

    for entry in std::fs::read_dir(&base_dir)? {
        let entry = entry?;
        let dir_name = entry.file_name().into_string().expect("file was not utf8");

        // From v523-2025-12-12-01-01-01-deadbeef.99, extract the .99
        if let Some(dir_attempt) = dir_name.strip_prefix(&format!("{version}.")) {
            let dir_attempt = dir_attempt.parse::<i32>().unwrap_or_else(|_| {
                panic!(
                    "entry {dir_name} in {} malformed attempt number!",
                    base_dir.display()
                )
            });

            // If 99 is the highest we've seen so far, set best.
            if latest
                .as_ref()
                .map(|(best_attempt, _)| dir_attempt > *best_attempt)
                .unwrap_or(true)
            {
                latest = Some((dir_attempt, entry.path()));
            }
        }
    }

    Ok(latest.map(|l| l.1))
}

/// Put an unpacked installation at `dst`. Hosts write to flash storage, so a rename beats copying
/// hundreds of megabytes again. Copy only when `src` is on another filesystem.
fn move_installation(src: &Path, dst: &Path) -> Result<(), anyhow::Error> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }

    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::CrossesDevices => {
            info!(
                "{} is on another filesystem, copying instead",
                src.display()
            );
            dircpy::CopyBuilder::new(src, dst)
                .run()
                .context("copy deployment files to final location")?;
            std::fs::remove_dir_all(src)?;
            Ok(())
        }
        Err(e) => Err(e).context("move deployment files to final location"),
    }
}

/// A docker client that waits long enough to import a large image on a host's flash storage.
pub(crate) fn docker() -> Result<bollard::Docker, anyhow::Error> {
    Ok(bollard::Docker::connect_with_defaults()
        .context("docker daemon connect")?
        .with_timeout(Duration::from_secs(360)))
}

fn temp_dir(state: &AntHostAgentState) -> Result<TempDir, anyhow::Error> {
    let global_temp_dir = state.archive_root_dir.join("tmp");
    std::fs::create_dir_all(&global_temp_dir)?;

    Ok(tempfile::tempdir_in(global_temp_dir)?)
}

async fn install_service(
    State(state): State<AntHostAgentState>,
    Json(req): Json<InstallServiceRequest>,
) -> Result<impl IntoResponse, AntHostAgentError> {
    validate_path_component("service_id", &req.service_id)?;
    validate_path_component("version", &req.version)?;

    let file_name = deployment_file_name(&req.service_id, &req.version);
    let file_path = state.archive_root_dir.join(file_name);
    info!(
        "Installing [{}] version [{}] from [{}]...",
        req.service_id,
        req.version,
        file_path.display()
    );

    let file = std::fs::File::open(&file_path).map_err(|e| match e.kind() {
        ErrorKind::NotFound => AntHostAgentError::validation_msg(
            format!(
                "No deployment tarball found for: {} version {}",
                req.service_id, req.version
            )
            .as_str(),
        ),
        _ => AntHostAgentError::InternalServerError("ANT-ERR-115", Some(e.into())),
    })?;

    let versioned_install_dir = {
        let tmp_dst = temp_dir(&state)?;

        let mut deployment = tar::Archive::new(GzDecoder::new(file));
        info!("Unpacking installation to: {}", tmp_dst.path().display());
        deployment
            .unpack(&tmp_dst)
            .context("attempted to unpack malformed tarfile")?;

        let dst = versioned_install_dir(&state.install_root_dir, &req.service_id, &req.version)?;

        info!(
            "Moving installation from [{}] to [{}]",
            tmp_dst.path().display(),
            dst.display()
        );
        move_installation(tmp_dst.path(), &dst)?;
        // Nothing is left at the temp path, so there's nothing for TempDir to clean up.
        let _ = tmp_dst.keep();

        dst
    };

    let systemd_unit_path = versioned_install_dir.join(unit_name(&req.service_id));
    if std::fs::exists(&systemd_unit_path)? {
        let mut handlebars = Handlebars::new();
        handlebars.set_strict_mode(true);
        handlebars.register_escape_fn(no_escape);

        handlebars
            .register_template_file("systemd", &systemd_unit_path)
            .context("handlebars compilation")?;

        let mut variables = ant_library::env::env_vars_to_map(&versioned_install_dir.join(".env"))?;

        variables.insert(
            "INSTALL_DIR".to_string(),
            versioned_install_dir
                .to_str()
                .expect("destination was not string")
                .to_string(),
        );

        info!(
            "Rendering systemd template: {}",
            systemd_unit_path.display()
        );
        let content = handlebars
            .render("systemd", &variables)
            .map_err(|e| match e.reason() {
                handlebars::RenderErrorReason::MissingVariable(Some(var)) => {
                    debug!("Replacement variables: {:#?}", variables);
                    AntHostAgentError::validation_msg(&format!(
                        "Unknown template variable replacement attempt of [{var}] in file: {}",
                        unit_name(&req.service_id)
                    ))
                }
                r => {
                    error!(
                        "Failed to render template: {}",
                        ant_library::errors::chain(&r)
                    );
                    AntHostAgentError::validation_msg(&format!(
                        "Failed to replace template: {}",
                        unit_name(&req.service_id)
                    ))
                }
            })?;

        let mut temp_unit_file =
            tempfile::NamedTempFile::new().context("create temp systemd unit file")?;
        info!(
            "Writing temp unit [{}] file with rendered data...",
            temp_unit_file.path().display()
        );
        temp_unit_file
            .write_all(content.as_bytes())
            .context("writing to temp systemd unit file")?;

        info!(
            "Replacing [{}] with [{}]",
            temp_unit_file.path().display(),
            systemd_unit_path.display()
        );
        std::fs::copy(temp_unit_file.path(), systemd_unit_path)
            .context("copying to systemd unit file")?;
    }

    let docker_img_path = versioned_install_dir.join("docker-image.tar");
    if std::fs::exists(&docker_img_path).context("docker img exists failed")? {
        info!("Loading docker image...");

        let docker_img_file = File::open(docker_img_path)
            .await
            .context("opening docker image")?;
        let docker_img_bytes = codec::FramedRead::new(docker_img_file, codec::BytesCodec::new())
            .map(|r| r.map(|bytes| bytes.freeze()));

        debug!("Connecting to docker daemon...");
        let docker = docker()?;

        let mut import_out = docker.import_image_stream(
            bollard::query_parameters::ImportImageOptions {
                ..Default::default()
            },
            docker_img_bytes,
            None,
        );

        debug!("Start loading docker image...");
        while let Some(val) = import_out.next().await {
            let build_info = val.context("loading docker image")?;
            if let Some(detail) = &build_info.error_detail {
                error!(
                    "Failed to load image: {}",
                    detail.message.as_deref().unwrap_or("")
                );
                return Err(AntHostAgentError::validation_msg(
                    "Failed to load docker image.",
                ));
            }

            if let Some(stream) = &build_info.stream {
                info!("load docker image: {}", stream.trim());

                if stream.contains("Loaded image") {
                    break;
                }
            }

            warn!("Unknown value: {:#?}", build_info);
        }
    }

    Ok((StatusCode::OK, "Service installed."))
}

#[derive(Deserialize, Serialize)]
pub struct DisableServiceRequest {
    service_id: String,
}

async fn disable_service(
    State(state): State<AntHostAgentState>,
    Json(req): Json<DisableServiceRequest>,
) -> Result<impl IntoResponse, AntHostAgentError> {
    validate_path_component("service_id", &req.service_id)?;

    let systemd = state.systemd.as_ref();
    let unit_name = unit_name(&req.service_id);

    systemd.disable_unit_file(&unit_name).await?;
    // Stop through systemd: killing the process instead gets it restarted by `Restart=always`.
    systemd.stop_unit(&unit_name).await?;
    // A failed unit stays failed after it stops, and systemd reports it until it's reset.
    systemd.reset_failed_unit(&unit_name).await?;
    remove_unit_file(&unit_path(&state.unit_dir, &req.service_id))?;
    remove_socket(systemd, &state.unit_dir, &req.service_id).await?;
    remove_identity_unit(systemd, &state.unit_dir, &req.service_id).await?;
    remove_reload_units(systemd, &state.unit_dir, &req.service_id).await?;
    remove_bouncer_unit(systemd, &state.unit_dir, &req.service_id).await?;
    // A copy of its secrets or its certificate would work until they were changed or expired.
    let credstore = service_credstore_dir(&state.credstore_dir, &req.service_id);
    match std::fs::remove_dir_all(&credstore) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => {
            return Err(anyhow::Error::from(e)
                .context(format!("remove {}", credstore.display()))
                .into())
        }
    }
    // A stopped service's installations are only code and logs, ~/persist keeps its data.
    crate::eviction::remove_service(
        &state.install_root_dir,
        &state.archive_root_dir,
        &req.service_id,
    )?;

    systemd.reload().await?;

    // De-register (unless of course it's the service registry itself)
    if req.service_id != "ant-matchmaker" {
        state
            .sd
            .deregister_local_service(&req.service_id)
            .await
            .context("deregister ant-matchmaker service")?;
    }

    Ok((StatusCode::OK, "Service disabled."))
}

async fn register_service(
    State(state): State<AntHostAgentState>,
    TypedHeader(service_id): TypedHeader<XAntServiceIdHeader>,
    TypedHeader(version): TypedHeader<XAntVersionHeader>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AntHostAgentError> {
    validate_path_component("X-Ant-Service-Id", &service_id.0)?;
    validate_path_component("X-Ant-Version", &version.0)?;

    let path = state
        .archive_root_dir
        .join(deployment_file_name(&service_id.0, &version.0));
    info!("Registering service: {}", path.display());
    let mut file = File::create(&path).await?;

    let mut field = multipart
        .next_field()
        .await
        .map_err(|e| {
            AntHostAgentError::validation("No field found in multipart request!", Some(e.into()))
        })?
        .ok_or(AntHostAgentError::validation_msg(
            "No bytes field found in request!",
        ))?;

    // Chunks are a few KB, so log progress only every thousand of them.
    let mut chunks = 0;
    let mut written = 0;
    while let Some(bytes) = field.chunk().await.unwrap() {
        file.write_all(&bytes).await?;
        chunks += 1;
        written += bytes.len();
        if chunks % 1000 == 0 {
            info!(
                "Wrote [{}] to [{}]...",
                humansize::format_size(written, DECIMAL),
                path.display()
            );
        }
    }
    file.flush().await?;
    info!(
        "Wrote [{}] to [{}]",
        humansize::format_size(written, DECIMAL),
        path.display()
    );

    Ok((StatusCode::OK, "Service registered."))
}

#[derive(Serialize, Deserialize)]
pub struct GetServiceRequest {
    pub service_id: String,
}

#[derive(Serialize, Deserialize)]
pub struct ServiceInfo {
    pub version: String,
}

#[derive(Serialize, Deserialize)]
pub struct GetServiceResponse {
    pub service: Option<ServiceInfo>,
}

async fn get_service(
    State(state): State<AntHostAgentState>,
    Query(req): Query<GetServiceRequest>,
) -> Result<impl IntoResponse, AntHostAgentError> {
    validate_path_component("service_id", &req.service_id)?;

    let version_file = state
        .install_root_dir
        .join(&req.service_id)
        .join("current")
        .join("VERSION");

    let service = match std::fs::read_to_string(&version_file) {
        Ok(contents) => Some(ServiceInfo {
            version: contents.trim().to_string(),
        }),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => {
            return Err(AntHostAgentError::InternalServerError(
                "ANT-ERR-116",
                Some(e.into()),
            ))
        }
    };

    Ok(Json(GetServiceResponse { service }))
}

pub fn routes() -> Routes<AntHostAgentState> {
    Routes::new()
        .get("/service", get(get_service))
        .post("/service", post(enable_service))
        .post("/bounce", post(bounce_service))
        .delete("/service", delete(disable_service))
        .post("/service-installation", post(install_service))
        .post(
            "/service-registration",
            post(register_service).layer(
                DefaultBodyLimit::max(1000 * 1000 * 1000), // 1GB
            ),
        )
}

#[cfg(test)]
mod test {
    use std::collections::HashMap;

    use handlebars::{no_escape, Handlebars};
    use tempfile::TempDir;

    use std::time::Duration;

    use super::{
        docker, move_installation, remove_unit_file, systemd_unit_file_content, write_unit_file,
    };

    /// Units used to be symlinks into one version's directory. Eviction deletes old versions, so
    /// such a symlink can dangle, and writing through it fails.
    #[test]
    fn write_unit_file_replaces_a_dangling_symlink() {
        let dir = TempDir::new().unwrap();
        let unit = dir.path().join("ant-on-the-web.service");
        std::os::unix::fs::symlink(
            dir.path().join("527.1").join("ant-on-the-web.service"),
            &unit,
        )
        .unwrap();

        assert!(write_unit_file(&unit, "[Unit]\n").unwrap());

        assert!(!std::fs::symlink_metadata(&unit).unwrap().is_symlink());
        assert_eq!(std::fs::read_to_string(&unit).unwrap(), "[Unit]\n");
    }

    /// Even a working symlink goes: its target is deleted with its version some day.
    #[test]
    fn write_unit_file_replaces_a_symlink_with_the_same_content() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("target.service");
        std::fs::write(&target, "[Unit]\n").unwrap();
        let unit = dir.path().join("ant-on-the-web.service");
        std::os::unix::fs::symlink(&target, &unit).unwrap();

        assert!(write_unit_file(&unit, "[Unit]\n").unwrap());

        assert!(!std::fs::symlink_metadata(&unit).unwrap().is_symlink());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "[Unit]\n");
    }

    #[test]
    fn write_unit_file_with_the_same_content_is_unchanged() {
        let dir = TempDir::new().unwrap();
        let unit = dir.path().join("ant-on-the-web.service");
        std::fs::write(&unit, "[Unit]\n").unwrap();

        assert!(!write_unit_file(&unit, "[Unit]\n").unwrap());
    }

    #[test]
    fn systemd_unit_loads_each_secret_as_a_credential() {
        let unit = systemd_unit_file_content(
            "ant-on-the-web",
            false,
            &["jwt", "db_password"],
            None,
            std::path::Path::new("/etc/credstore/typesofants"),
        );

        assert!(unit.contains(
            "LoadCredential=jwt.secret:/etc/credstore/typesofants/ant-on-the-web/jwt.secret\n"
        ));
        assert!(unit.contains(
            "LoadCredential=db_password.secret:/etc/credstore/typesofants/ant-on-the-web/db_password.secret\n"
        ));
        assert!(unit.contains("Environment=TYPESOFANTS_SECRET_DIR=/run/credentials/%n\n"));
        assert!(!unit.contains("current/secrets"));
    }

    #[test]
    fn systemd_unit_without_secrets_loads_no_credentials() {
        let unit = systemd_unit_file_content(
            "ant-host-agent",
            false,
            &[],
            None,
            std::path::Path::new("/etc/credstore/typesofants"),
        );

        assert!(!unit.contains("LoadCredential"));
    }

    #[test]
    fn remove_unit_file_removes_the_unit() {
        let dir = TempDir::new().unwrap();
        let unit = dir.path().join("ant-matchmaker-infra.service");
        std::fs::write(&unit, "[Unit]").unwrap();

        remove_unit_file(&unit).unwrap();

        assert!(!unit.exists());
    }

    /// Stopping a service twice, or one that was never enabled, is fine.
    #[test]
    fn remove_unit_file_without_a_unit_is_ok() {
        let dir = TempDir::new().unwrap();

        remove_unit_file(&dir.path().join("ant-matchmaker-infra.service")).unwrap();
    }

    #[test]
    fn move_installation_moves_the_unpacked_files() {
        let root = TempDir::new().unwrap();
        let src = root.path().join("tmp").join(".tmpabc");
        std::fs::create_dir_all(src.join("bin")).unwrap();
        std::fs::write(src.join("bin").join("run.sh"), "exec ./ant").unwrap();
        let dst = root
            .path()
            .join("service")
            .join("ant-data-farm")
            .join("664.1");

        move_installation(&src, &dst).unwrap();

        assert_eq!(
            std::fs::read_to_string(dst.join("bin").join("run.sh")).unwrap(),
            "exec ./ant"
        );
        assert!(!src.exists());
    }

    /// Importing a large image on a host's flash storage takes minutes, more than bollard's
    /// default of 120 seconds.
    #[test]
    fn docker_waits_for_slow_image_imports() {
        assert_eq!(docker().unwrap().timeout(), Duration::from_secs(360));
    }

    #[test]
    fn handlebars_no_replace_equals() {
        let mut handlebars = Handlebars::new();
        handlebars.set_strict_mode(true);
        handlebars.register_escape_fn(no_escape);

        let mut variables = HashMap::new();
        variables.insert("VARIABLE".to_string(), "a=b");

        let output = handlebars
            .render_template("data {{VARIABLE}}", &variables)
            .unwrap();

        assert_eq!(output, "data a=b");
    }
}
