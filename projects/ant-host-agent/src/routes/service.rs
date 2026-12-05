use ant_library::headers::{XAntServiceIdHeader, XAntVersionHeader};
use anthill_manifest::{AnthillManifest, AnthillManifestError};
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
use zbus_systemd::{systemd1::ManagerProxy, zbus};

use std::default::Default;

use crate::{
    err::AntHostAgentError,
    state::AntHostAgentState,
    systemd::{restart_unit, slice::SLICE_NAME, SystemdUnitError},
};

fn unit_name(service_id: &str) -> String {
    format!("{service_id}.service")
}

/// Service IDs and versions become file names, directory names and systemd unit names, so they
/// must not be able to point anywhere else, like "../escaped" or "x/../../etc".
pub(crate) fn validate_path_component(field: &str, value: &str) -> Result<(), AntHostAgentError> {
    let valid = !value.is_empty()
        && !value.contains("..")
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));

    if !valid {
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

#[instrument(skip(manager))]
async fn enable_unit(manager: &ManagerProxy<'_>, unit_path: &Path) -> Result<(), anyhow::Error> {
    info!("Enabling service...");
    let enable = manager
        .enable_unit_files(vec![unit_path.to_str().unwrap().to_string()], false, true)
        .await;

    match enable {
        Ok(unit) => {
            info!("Enabled unit: {:?}", unit);
        }
        Err(zbus::Error::MethodError(name, _, _))
            if name == "org.freedesktop.systemd1.NoSuchUnit" =>
        {
            warn!("No such unit file: {}", unit_path.display());
        }
        Err(e) => {
            error!(
                "Failed to enable unit file: {}, {}",
                unit_path.display(),
                ant_library::errors::chain(&e)
            );
            return Err(anyhow::Error::from(e));
        }
    }

    Ok(())
}

/// Make a symlink `symlink` pointing to `to`, atomically, via making a temp file and moving it into place.
fn symlink(symlink: &Path, to: &Path) -> Result<(), anyhow::Error> {
    info!(
        "Changing symlink {} to point to {}",
        symlink.display(),
        to.display()
    );
    let tmp_link = symlink.with_added_extension("new");

    info!("Creating temporary: {}", tmp_link.display());
    std::os::unix::fs::symlink(to, &tmp_link).context("creating <symlink>.new")?;

    info!("Renaming {} to {}", tmp_link.display(), symlink.display());
    std::fs::rename(&tmp_link, &symlink).context("renaming <symlink>.new to <symlink>")?;

    Ok(())
}

/// Every project has the same-looking systemd file. It delegates to the relevant version by
/// resolving through symlinks in the ExecStart declaration. Each of the manifest's `secrets` is
/// loaded from the credstore by systemd, visible only to this unit while it runs.
fn systemd_unit_file_content(service_id: &str, secrets: &[&str], credstore_dir: &Path) -> String {
    let credentials: String = secrets
        .iter()
        .map(|name| {
            format!(
                "LoadCredential={name}.secret:{}\n",
                credstore_dir
                    .join(service_id)
                    .join(format!("{name}.secret"))
                    .display()
            )
        })
        .collect();

    format!(
        "[Unit]
Description={service_id}

[Service]
Type=simple
EnvironmentFile=/home/ant/service/{service_id}/current/.env
{credentials}Environment=TYPESOFANTS_SECRET_DIR=/run/credentials/%n
ExecStart=/home/ant/service/{service_id}/current/run.sh
WorkingDirectory=/home/ant/service/{service_id}/current
Slice={SLICE_NAME}
Restart=always

[Install]
WantedBy=multi-user.target
"
    )
}

fn unit_path(service_id: &str) -> PathBuf {
    PathBuf::from("/")
        .join("etc")
        .join("systemd")
        .join("system")
        .join(unit_name(service_id))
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

/// Creates a global systemd unit file for this service, the ExecStart of which points to
/// the symlinked "current" directory, which can switch per version.
#[instrument(skip(manifest))]
async fn ensure_systemd(
    service_id: &str,
    manifest: &AnthillManifest,
    credstore_dir: &Path,
) -> Result<(), anyhow::Error> {
    let unit_path = unit_path(service_id);

    let secrets: Vec<&str> = manifest.secrets.iter().map(|s| s.name()).collect();
    let content = systemd_unit_file_content(service_id, &secrets, credstore_dir);

    if write_unit_file(&unit_path, &content)? {
        info!(
            "The systemd file {} didn't exist or was outdated",
            unit_path.display()
        );

        let conn = zbus::Connection::system().await.expect("system connection");
        let manager = zbus_systemd::systemd1::ManagerProxy::new(&conn)
            .await
            .context("manager init")?;

        enable_unit(&manager, &unit_path).await?;

        manager.reload().await.context("daemon reload")?;
    } else {
        info!("The systemd file was healthy, skipping.");
    }

    return Ok(());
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

    let conn = zbus::Connection::system().await.expect("system connection");
    let manager = zbus_systemd::systemd1::ManagerProxy::new(&conn)
        .await
        .context("manager init")?;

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

    if let Some(active_version_dir) = active_version_dir {
        info!("Symlinking new previous");
        symlink(&previous_dir, &active_version_dir).context("symlink previous")?;
    }
    info!("Symlinking new current...");
    symlink(&current_dir, &incoming_version_dir).context("symlink current")?;

    let manifest = AnthillManifest::from_file(&current_dir.join("anthill.json"))?;

    ensure_systemd(&req.service_id, &manifest, &state.credstore_dir)
        .await
        .context("ensure systemd")?;

    info!("Starting service...");
    if !bounce(&manager, &unit_name).await? {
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

/// Restart a unit and wait until it's running, false when it failed to start. Enable bounces after
/// switching `current`, `/service/bounce` without switching.
async fn bounce(manager: &ManagerProxy<'_>, unit_name: &str) -> Result<bool, AntHostAgentError> {
    match restart_unit(manager, unit_name).await? {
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

    let conn = zbus::Connection::system()
        .await
        .context("systemd connection")?;
    let manager = ManagerProxy::new(&conn).await.context("manager init")?;

    info!("Bouncing {}...", req.service_id);
    if !bounce(&manager, &unit_name(&req.service_id)).await? {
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
            let dir_attempt = dir_attempt.parse::<i32>().expect(&format!(
                "entry {dir_name} in {} malformed attempt number!",
                base_dir.display()
            ));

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

        let manifest = match AnthillManifest::from_file(&tmp_dst.path().join("anthill.json")) {
            Ok(manifest) => Ok(Some(manifest)),
            Err(AnthillManifestError::Io(e)) if matches!(e.kind(), ErrorKind::NotFound) => Ok(None),
            Err(e) => Err(e),
        }?;

        let versioned = manifest
            .and_then(|m| m.deployment)
            .and_then(|d| d.versioned)
            .unwrap_or(true);

        let version = if versioned { &req.version } else { "service" };
        let dst = versioned_install_dir(&state.install_root_dir, &req.service_id, &version)?;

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
                    return AntHostAgentError::validation_msg(&format!(
                        "Unknown template variable replacement attempt of [{var}] in file: {}",
                        unit_name(&req.service_id)
                    ));
                }
                r => {
                    error!("Failed to render template: {r}");
                    return AntHostAgentError::validation_msg(&format!(
                        "Failed to replace template: {}",
                        unit_name(&req.service_id)
                    ));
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
            .map(|r| r.expect("reading docker image").freeze());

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
            if build_info.error.is_some() || build_info.error_detail.is_some() {
                error!(
                    "Failed to load image: {}",
                    build_info.error.unwrap_or("".to_string())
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

async fn disable_unit(manager: &ManagerProxy<'_>, unit_name: &String) {
    info!("Disabling service {unit_name}...");
    let disable = manager
        .disable_unit_files(vec![unit_name.clone()], false)
        .await;
    match disable {
        Ok(job) => {
            info!("Service disabled: {job:?}");
        }
        Err(zbus::Error::MethodError(name, msg, _)) => {
            info!("No such service running: {name}, {msg:?}. Ignoring...");
        }
        Err(e) => {
            panic!("Disabling previous unit failed: {e}");
        }
    }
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

    let conn = zbus::Connection::system().await.expect("system connection");
    let manager = zbus_systemd::systemd1::ManagerProxy::new(&conn)
        .await
        .expect("manager init");

    let unit_name = unit_name(&req.service_id);

    disable_unit(&manager, &unit_name).await;
    // Stop through systemd: killing the process instead gets it restarted by `Restart=always`.
    match manager
        .stop_unit(unit_name.clone(), "replace".to_string())
        .await
    {
        Ok(_) => {}
        // Already gone, e.g. a retired service whose unit was removed before.
        Err(zbus::Error::MethodError(name, _, _))
            if name.as_str() == "org.freedesktop.systemd1.NoSuchUnit" =>
        {
            info!("{unit_name} is not loaded, nothing to stop");
        }
        Err(e) => return Err(anyhow::Error::from(e).context("stop unit").into()),
    }
    remove_unit_file(&unit_path(&req.service_id))?;
    // A stopped service's installations are only code and logs, ~/persist keeps its data.
    crate::eviction::remove_service(
        &state.install_root_dir,
        &state.archive_root_dir,
        &req.service_id,
    )?;

    manager.reload().await.expect("reload");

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
            &["jwt", "db_password"],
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
            &[],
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
