use std::{
    collections::{BTreeSet, HashMap},
    fs::{exists, File},
    path::PathBuf,
};

use ant_host_agent::routes::secret::PutSecretRequest;
use ant_library::{identity, services::ServiceInstance};
use anthill_manifest::AnthillManifest;
use anyhow::Context;
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use tar::Archive;
use tempfile::tempdir_in;
use tokio::{fs::OpenOptions, io::AsyncWriteExt};
use tracing::{info, warn};

use crate::{
    event_loop::{deploy::ant_host_agent, observability::role},
    fs::{
        artifact_persist_dir, envs_persist_dir, global_envs_file_name, project_envs_file_name,
        scratch_dir,
    },
    secrets::SecretId,
    state::AntZookeeperState,
};

/// The manifest inside an artifact, read without unpacking the rest of it.
pub(crate) fn artifact_manifest(artifact_path: &PathBuf) -> Result<AnthillManifest, anyhow::Error> {
    Ok(serde_json::from_str(&artifact_anthill_json(
        artifact_path,
    )?)?)
}

/// The artifact's anthill.json as it was built, which an older artifact's may be in a form
/// AnthillManifest no longer reads.
pub(crate) fn artifact_anthill_json(artifact_path: &PathBuf) -> Result<String, anyhow::Error> {
    let artifact = File::open(artifact_path)?;
    let mut archive = Archive::new(GzDecoder::new(artifact));
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.path()?.file_name() == Some(std::ffi::OsStr::new("anthill.json")) {
            let mut content = String::new();
            std::io::Read::read_to_string(&mut entry, &mut content)?;
            return Ok(content);
        }
    }
    anyhow::bail!("no anthill.json in {}", artifact_path.display())
}

/// Push every secret in the revision's manifest to the host's credstore, where the unit loads
/// them with `LoadCredential=`. Artifacts never contain secrets.
pub async fn push_secrets_step(
    state: &AntZookeeperState,
    revision: &str,
    project: &str,
    environment: &str,
    host: &str,
) -> Result<(), anyhow::Error> {
    let (_, host_arch) = state
        .db
        .get_host(host)
        .await?
        .with_context(|| format!("host not found: {host}"))?;
    let (_, _, artifact_relative_path) = state
        .db
        .get_artifact_by_revision(revision, project, Some(&host_arch))
        .await?
        .with_context(|| format!("no {host_arch:?} artifact of {project} for {revision}"))?;
    let artifact_path = artifact_persist_dir(&state.root_dir).join(artifact_relative_path);
    let manifest = {
        let artifact_path = artifact_path.clone();
        tokio::task::spawn_blocking(move || artifact_manifest(&artifact_path)).await??
    };

    let ant_host_agent = ant_host_agent(state, host).await?;

    for secret in manifest.secrets {
        // Bytes, not text: a secret can be key material, the application decides how to read it.
        // It's decrypted in memory, on disk it's only ever encrypted.
        let value = {
            let secrets = state.secrets.clone();
            let environment = environment.to_string();
            let name = secret.name.clone();
            let host = secret.host_specific.then(|| host.to_string());
            tokio::task::spawn_blocking(move || {
                secrets.read(SecretId::new(&environment, &name, host.as_deref()))
            })
            .await??
        };

        info!("Pushing secret [{}] to [{host}]", secret.name);
        ant_host_agent
            .put_secret(
                PutSecretRequest {
                    service_id: project.to_string(),
                    name: secret.name.clone(),
                },
                value,
            )
            .await?;
    }

    Ok(())
}

fn source_env_variables(
    state: &AntZookeeperState,
    service_instance: &ServiceInstance,
    manifest: &AnthillManifest,
    project: &str,
    version: &str,
    environment: &str,
) -> Result<HashMap<String, String>, anyhow::Error> {
    let mut variables = env_variables(&state.root_dir, manifest, project, version, environment)?;

    for (k, v) in service_instance
        .additional_vars
        .as_ref()
        .unwrap_or(&HashMap::new())
    {
        variables.insert(k.clone(), v.clone());
    }

    Ok(variables)
}

/// A Docker project's image, named by its contents, like ant-data-farm:3d808b37d9bc: `ah build`
/// names it in docker-compose.yml before ant-zookeeper renders the rest, so a version that builds
/// the same image leaves its containers running.
pub const IMAGE_VARIABLE: &str = "IMAGE";

/// The variables every instance of `project` gets in `environment`, before its services.json
/// entry's own.
fn env_variables(
    root_dir: &PathBuf,
    manifest: &AnthillManifest,
    project: &str,
    version: &str,
    environment: &str,
) -> Result<HashMap<String, String>, anyhow::Error> {
    let source_files = vec![
        envs_persist_dir(root_dir).join(global_envs_file_name(environment)),
        envs_persist_dir(root_dir).join(project_envs_file_name(project, environment)),
    ];

    let mut variables = HashMap::<String, String>::new();
    for path in source_files {
        let v = ant_library::env::env_vars_to_map(&path)?;
        variables.extend(v);
    }

    variables.insert(
        "PERSIST_DIR".to_string(),
        format!("/home/ant/persist/{project}"),
    );
    // Where systemd puts the unit's credentials, see LoadCredential= in ant-host-agent's unit.
    variables.insert(
        "SECRETS_DIR".to_string(),
        format!("/run/credentials/{project}.service"),
    );
    variables.insert("VERSION".to_string(), version.to_string());

    variables.extend(manifest.to_port_env_vars());

    Ok(variables)
}

/// The variables a mustache template interpolates that `variables` has no value for. Sections,
/// comments, partials and delimiter changes aren't interpolations.
fn undefined_variables(template: &str, variables: &HashMap<String, String>) -> BTreeSet<String> {
    let mut undefined = BTreeSet::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            break;
        };
        let tag = after[..end].trim();
        if !tag.starts_with(['#', '^', '/', '!', '>', '=']) {
            let name = tag.trim_start_matches(['{', '&']).trim();
            if !name.is_empty() && !variables.contains_key(name) {
                undefined.insert(name.to_string());
            }
        }
        rest = &after[end + 2..];
    }
    undefined
}

/// One of the contracts is that docker-compose files that look like:
///     volume: "{{PERSIST_DIR}}/my-dir:/app/dir"
/// will eventually be replaced by the right PERSIST_DIR variable according to the environment:
///     volume: "/persist/my-dir:/app/dir"
/// So we need to mustache-replace the docker-compose.yml file that we find
async fn render_docker_compose(
    state: &AntZookeeperState,
    service_instance: &ServiceInstance,
    manifest: &AnthillManifest,
    dest: &PathBuf,
    project: &str,
    version: &str,
    environment: &str,
) -> Result<(), anyhow::Error> {
    info!("Rendering docker-compose file...");

    let docker_compose_path = dest.join("docker-compose.yml");

    if !exists(&docker_compose_path)? {
        info!("No docker compose file found.");
        return Ok(());
    }

    let template = mustache::compile_path(&docker_compose_path)?;
    let variables = source_env_variables(
        state,
        service_instance,
        manifest,
        project,
        version,
        environment,
    )?;
    // mustache renders a variable it has no value for as nothing, so a missing one would only
    // show on the host, when docker-compose refuses the file.
    let undefined =
        undefined_variables(&std::fs::read_to_string(&docker_compose_path)?, &variables);
    if !undefined.is_empty() {
        anyhow::bail!(
            "{project}'s docker-compose.yml names variables nothing defines in {environment}: {}",
            undefined.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    let variables = mustache::Data::Map(
        variables
            .into_iter()
            .map(|(k, v)| {
                // The mustache engine takes a line like:
                //  VARIABLE="my-value"
                // and interpolated the quotes into &quot; into the docker-compose file, so remove the leading ones first.
                (
                    k,
                    v.trim_end_matches("\"")
                        .trim_start_matches("\"")
                        .to_string(),
                )
            })
            .map(|(k, v)| (k, mustache::Data::String(v)))
            .collect(),
    );

    // Create in a temp place in case something fails
    info!("Interpolating variables {:?}", variables);
    let mut docker_compose_file = File::create(dest.join(".__docker-compose.yml"))?;
    template.render_data(&mut docker_compose_file, &variables)?;

    info!("Renaming temp file .__docker-compose.yml to docker-compose.yml");
    std::fs::rename(
        dest.join(".__docker-compose.yml"),
        dest.join("docker-compose.yml"),
    )?;

    Ok(())
}

async fn inject_env_file(
    state: &AntZookeeperState,
    service_instance: &ServiceInstance,
    manifest: &AnthillManifest,
    dest: &PathBuf,
    project: &str,
    version: &str,
    environment: &str,
) -> Result<(), anyhow::Error> {
    info!("Creating .env file...");

    let mut env_file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(dest.join(".env"))
        .await?;
    for (key, value) in source_env_variables(
        state,
        service_instance,
        manifest,
        project,
        version,
        environment,
    )? {
        let escaped_value = value.replace(r#"""#, r#"\""#);
        let content = format!("{}=\"{}\"\n", key, escaped_value);
        info!("Writing trimmed config [{}]", content.trim());

        env_file.write_all(content.as_bytes()).await?;
    }

    Ok(())
}

async fn inject_version_file(dest: &PathBuf, version: &str) -> Result<(), anyhow::Error> {
    tokio::fs::write(dest.join("VERSION"), &version).await?;
    Ok(())
}

pub async fn replicate_artifact_step(
    state: &AntZookeeperState,
    revision: &str,
    project: &str,
    environment: &str,
    host: &str,
) -> Result<(), anyhow::Error> {
    let (_, host_arch) = state.db.get_host(host).await?.expect("host exists");

    let (_, version, artifact_relative_path) = state
        .db
        .get_artifact_by_revision(revision, project, Some(&host_arch))
        .await?
        .unwrap();

    let services = state.services.read()?;
    let service_instance = services
        .service_instance(project, host)
        .ok_or(anyhow::Error::msg(format!(
            "cannot deploy to a [{host}] that doesn't have service [{project}] defined in services.json!"
        )))?;

    let artifact_path = artifact_persist_dir(&state.root_dir).join(artifact_relative_path);

    // The host's tarball is made and sent from here, and removed with it when the step ends, failed
    // or not: no one needs it again, the host keeps its own copy.
    let dir = tempdir_in(scratch_dir(&state.root_dir))?;

    // Construct a new tarball using the build artifact in artifact_path and inject .env and other files.
    let service_file_path = {
        // Unpack to a directory
        let unpack_dir_path = {
            let unpack_dir_path = dir.path().join("unpack");
            info!(
                "Unpacking tarball [{}] to [{}]",
                artifact_path.display(),
                unpack_dir_path.display()
            );
            // Unpacking hundreds of MB blocks for seconds, keep it off the async runtime.
            {
                let artifact_path = artifact_path.clone();
                let unpack_dir_path = unpack_dir_path.clone();
                tokio::task::spawn_blocking(move || -> Result<(), anyhow::Error> {
                    let artifact = File::open(&artifact_path)?;
                    Archive::new(GzDecoder::new(&artifact)).unpack(&unpack_dir_path)?;
                    Ok(())
                })
                .await??;
            }

            let manifest = AnthillManifest::from_file(&unpack_dir_path.join("anthill.json"))
                .context("failed to find anthill.json in unpacked contents")?;

            // Its identity unit asks for the certificate as the version starts, which ant-notary
            // issues only once the entry is there.
            if manifest.tls.is_some() {
                let role = role(&manifest, environment)?;
                let name = identity::server_name(project, host, role.as_str());
                // Not fatal: certificates outlive a dead ant-notary, and so does a redeploy. A
                // host without its entry fails at enable_service instead (ANT-ERR-217).
                match state.registrar.ensure_entry(host, &name, project).await {
                    Ok(true) => info!("Wrote {name}'s entry on {host}"),
                    Ok(false) => {}
                    Err(e) => warn!(
                        "ANT-ERR-224: couldn't check {name}'s entry on {host}: {}",
                        ant_library::errors::chain(e.as_ref())
                    ),
                }
            }

            inject_env_file(
                state,
                service_instance,
                &manifest,
                &unpack_dir_path,
                project,
                &version,
                environment,
            )
            .await?;

            inject_version_file(&unpack_dir_path, &version).await?;

            render_docker_compose(
                state,
                service_instance,
                &manifest,
                &unpack_dir_path,
                project,
                &version,
                environment,
            )
            .await?;

            unpack_dir_path
        };

        // Create a new tarball with the new files injected
        let pack_file_path = {
            let pack_file_path = dir.path().join("pack.tar");
            info!("Repacking tarball to [{}].", pack_file_path.display());

            // This runs again for every host. On a 156MB artifact the fastest level took 2s against
            // 13s for the default, for a 20% larger tarball.
            {
                let pack_file_path = pack_file_path.clone();
                let unpack_dir_path = unpack_dir_path.clone();
                tokio::task::spawn_blocking(move || -> Result<(), anyhow::Error> {
                    let pack_file = File::create_new(&pack_file_path)?;
                    let mut archive =
                        tar::Builder::new(GzEncoder::new(pack_file, Compression::fast()));
                    archive.append_dir_all(".", &unpack_dir_path)?;
                    archive.into_inner()?.finish()?;
                    Ok(())
                })
                .await??;
            }

            pack_file_path
        };

        pack_file_path
    };

    let service_file = tokio::fs::File::open(service_file_path).await?;

    // Send the service file to ant-host-agent
    let ant_host_agent = ant_host_agent(state, host).await?;

    info!("Replicating service file to: {host}");
    ant_host_agent
        .register_service(project, &version, service_file)
        .await?;

    info!("Installing service file file to: {host}");
    ant_host_agent
        .install_service(ant_host_agent::routes::service::InstallServiceRequest {
            service_id: project.to_string(),
            version: version.to_string(),
        })
        .await?;

    Ok(())
}

#[cfg(test)]
mod test {
    use std::path::{Path, PathBuf};

    use anthill_manifest::{AnthillBuild, AnthillManifest};

    use super::{env_variables, undefined_variables, IMAGE_VARIABLE};

    /// Each Docker project ships its own docker-compose.yml, rendered with the variables its deploy
    /// gets: its own ports from its anthill.json, the rest from beta's and prod's build.cfg.
    #[test]
    fn every_docker_projects_compose_renders_in_beta_and_prod() {
        let root_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("dev-fs/dev-fs");
        let projects = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");

        let mut docker_projects = Vec::new();
        for entry in std::fs::read_dir(&projects).unwrap() {
            let path = entry.unwrap().path().join("anthill.json");
            if !path.exists() {
                continue;
            }
            let manifest = AnthillManifest::from_file(&path).unwrap();
            if matches!(manifest.build, AnthillBuild::Docker) {
                docker_projects.push(manifest);
            }
        }
        assert!(!docker_projects.is_empty());

        for manifest in &docker_projects {
            let compose_path = projects.join(&manifest.project).join("docker-compose.yml");
            // As `ah build` packs it, naming the image it built.
            let compose = std::fs::read_to_string(&compose_path)
                .unwrap_or_else(|e| {
                    panic!(
                        "{}: {}",
                        compose_path.display(),
                        ant_library::errors::chain(&e)
                    )
                })
                .replace(&format!("{{{{{IMAGE_VARIABLE}}}}}"), "proj:built");

            for environment in ["beta", "prod"] {
                let variables =
                    env_variables(&root_dir, manifest, &manifest.project, "v1", environment)
                        .unwrap();

                let undefined = undefined_variables(&compose, &variables);

                assert!(
                    undefined.is_empty(),
                    "{} in {environment}: {undefined:?}",
                    manifest.project
                );
            }
        }
    }
}
