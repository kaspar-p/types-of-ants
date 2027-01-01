use std::{collections::HashSet, os::unix::fs::PermissionsExt, path::Path, str::FromStr};

use ant_library::{
    host_architecture::HostArchitecture, manifest_file::ManifestFile, services::Services,
};
use ant_library_test::db::TestDatabase;
use ant_zookeeper::event_loop::{
    analytics::OWN_SCHEMAS,
    migrate::{apply_pending, connect, MigrationTarget},
    replicate::IMAGE_VARIABLE,
};
use anthill_manifest::{
    AnthillArchetype, AnthillBuild, AnthillBuildParallelism, AnthillManifest, AnthillObservability,
};
use anyhow::Context;
use async_tempfile::TempFile;
use bollard::body_full;
use clap_complete::engine::ArgValueCompleter;
use futures::StreamExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::{error, info, warn};

use crate::{complete::complete_projects, git::GitState};

pub fn find_up(filename: &str) -> std::path::PathBuf {
    let mut dir = std::env::current_dir().unwrap();

    loop {
        let candidate = dir.join(filename);
        if std::fs::exists(&candidate).unwrap() {
            return candidate;
        }

        dir = dir
            .parent()
            .expect(&format!("got to root without finding: {filename}"))
            .to_path_buf()
    }
}

#[derive(Clone, clap::Args)]
pub struct BuildCmd {
    #[arg(add = ArgValueCompleter::new(complete_projects))]
    project: String,

    #[arg(short, long, value_parser = HostArchitecture::from_str)]
    arch: Option<HostArchitecture>,

    #[arg(long, default_value_t = true)]
    persist: bool,
}

impl BuildCmd {
    pub fn new(project: String, arch: Option<HostArchitecture>, persist: bool) -> Self {
        Self {
            project,
            arch,
            persist,
        }
    }
}

pub struct DeploymentFile {
    pub file: TempFile,
    pub version: String,
    pub arch: HostArchitecture,
}

pub async fn build(cmd: BuildCmd) -> Vec<DeploymentFile> {
    let services: Services =
        serde_json::de::from_reader(std::fs::File::open(find_up("services.json")).unwrap())
            .unwrap();
    services.validate().expect("malformed services.json");

    let arches: HashSet<HostArchitecture> = if let Some(arch) = cmd.arch.as_ref() {
        [arch.clone()].into()
    } else {
        // [
        //     HostArchitecture::Aarch64,
        //     HostArchitecture::ArmV7,
        //     HostArchitecture::X86_64,
        // ]
        // .into()
        services
            .hosts()
            .map(|(_, h)| h)
            .filter(|h| h.services.iter().any(|s| s.project == cmd.project))
            .map(|h| h.architecture.clone())
            .collect()
    };

    if arches.is_empty() {
        panic!("No architectures found for project, is it in services.json?");
    }

    let git = GitState::new().expect("failed to fetch git state");
    let project_src = git.root.join("projects").join(&cmd.project);
    let manifest = AnthillManifest::from_file(&project_src.join("anthill.json")).expect(&format!(
        "Project {} had no anthill.json in its root.",
        cmd.project
    ));

    if let Some(AnthillArchetype::Postgres { migration_dir, .. }) = &manifest.archetype {
        refuse_unfit_tables(&cmd.project, &project_src.join(migration_dir))
            .await
            .expect("ANT-ERR-232: refused to build the database");
    }

    let files = match manifest.build_parallelism {
        AnthillBuildParallelism::Serial => {
            let mut files = vec![];
            for arch in arches {
                let cmd2 = cmd.clone();
                let git2 = git.clone();
                let proj = cmd2.project.clone();
                files.push(
                    build_arch(cmd2, &arch, &git2)
                        .await
                        .context(format!("building {} {}", proj, arch.as_str()))
                        .expect("build failed"),
                )
            }

            files
        }

        AnthillBuildParallelism::Parallel => {
            let mut handles = Vec::new();
            for arch in arches {
                let git2 = git.clone();
                let cmd2 = cmd.clone();
                let proj = cmd2.project.clone();
                let handle = tokio::task::spawn_blocking(|| async move {
                    build_arch(cmd2, &arch, &git2).await.context(format!(
                        "building {} {}",
                        proj,
                        arch.as_str()
                    ))
                });
                handles.push(handle);
            }

            let handles = futures::future::join_all(handles)
                .await
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
                .expect("task scheduling failed")
                .into_iter();

            let files = futures::future::join_all(handles)
                .await
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
                .expect("build failed");

            files
        }
    };

    if cmd.persist {
        for file in files {
            println!("path: \t{}", file.file.file_path().display());
            println!("arch: \t{}", file.arch.as_str());
            println!("version: \t{}", file.version);
            println!();

            let path = file.file.file_path().clone();
            file.file.persist(&path).await.unwrap();
        }

        return vec![];
    }

    return files;
}

#[tracing::instrument(skip(cmd, git))]
async fn build_arch<'a>(
    cmd: BuildCmd,
    arch: &'a HostArchitecture,
    git: &'a GitState,
) -> Result<DeploymentFile, anyhow::Error> {
    info!("BUILDING [{}] for [{}]...", cmd.project, arch.as_str());

    let deployment_file = build_artifact(&cmd, &arch, &git)
        .await
        .context("build failed")?;

    Ok(DeploymentFile {
        version: git.version(),
        file: deployment_file,
        arch: arch.clone(),
    })
}

async fn build_artifact<'a>(
    cmd: &'a BuildCmd,
    arch: &'a HostArchitecture,
    git: &'a GitState,
) -> Result<TempFile, anyhow::Error> {
    let project_src = git.root.join("projects").join(&cmd.project);
    if !std::fs::exists(&project_src).expect("project src exists") {
        return Err(anyhow::Error::msg(format!(
            "project directory {} does not exist",
            project_src.display()
        )));
    }

    let build_dir = project_src.join("build");
    let build_output_dir = build_dir.join("release").join(arch.as_str());
    match std::fs::remove_dir_all(&build_output_dir) {
        Ok(_) => Ok(()),
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound) => Ok(()),
        Err(e) => Err(e),
    }
    .context(format!(
        "removing build dir: {}",
        build_output_dir.display()
    ))?;
    tokio::fs::create_dir_all(&build_output_dir)
        .await
        .context("creating build dir")?;

    if !std::fs::exists(project_src.join("Makefile"))? {
        return Err(anyhow::anyhow!("No Makefile in {}", project_src.display()));
    }

    {
        let exit = tokio::process::Command::new("make")
            .args(["-C", project_src.to_str().unwrap()])
            .args([
                "-e",
                &format!(
                    "BUILD_OUTPUT_DIR={}",
                    build_output_dir.as_os_str().to_str().unwrap()
                ),
            ])
            .args(["-e", &format!("ARCH={}", arch.as_str())])
            .args(["-e", &format!("RUST_TARGET={}", arch.rust_target())])
            .args(["-e", &format!("PROMETHEUS_OS={}", arch.prometheus_os())])
            .args(["-e", &format!("PROMETHEUS_ARCH={}", arch.prometheus_arch())])
            .args(["-e", &format!("HASHICORP_ARCH={}", arch.hashicorp_arch())])
            .args(["-e", &format!("ALLOY_ARCH={}", arch.alloy_arch())])
            .args(["-e", &format!("commit_sha={}", git.head_sha)])
            .arg("release")
            .spawn()
            .context("starting make cmd failed")?
            .wait()
            .await
            .context("make cmd failed")?;

        if !exit.success() {
            tracing::error!("ANT-ERR-086: make failed");
            return Err(anyhow::Error::msg("make failed, see logs"));
        }
    }

    refuse_newer_glibc(&build_output_dir)?;

    // Copy all build results in
    let tmp_packaging_dir = {
        let tmp_build_dir = build_dir.join(format!("tmp.project.build"));
        tokio::fs::create_dir_all(&tmp_build_dir)
            .await
            .context("creating tmp dir")?;

        let tmp_packaging_dir =
            tempfile::tempdir_in(&tmp_build_dir).context("creating packaging dir")?;
        dircpy::copy_dir(&build_output_dir, &tmp_packaging_dir.path())
            .context(format!(
                "copying build output from {} to {}",
                build_output_dir.display(),
                tmp_packaging_dir.path().display()
            ))
            .context("copying tmp packaging")?;
        tmp_packaging_dir
    };

    let anthill = AnthillManifest::from_file(&project_src.join("anthill.json"))
        .context("read anthill.json")?;
    if matches!(anthill.archetype, Some(AnthillArchetype::Postgres { .. })) {
        refuse_database_without_hand(&build_output_dir)?;
    }

    // docker-image.tar: Copy image if the project is a Docker one.
    if matches!(anthill.build, AnthillBuild::Docker) {
        info!("... creating docker image");

        // Its own services only: ant-zookeeper renders it with the project's own variables.
        tokio::fs::copy(
            project_src.join("docker-compose.yml"),
            tmp_packaging_dir.path().join("docker-compose.yml"),
        )
        .await
        .with_context(|| format!("copy {}'s docker-compose.yml", cmd.project))?;

        let docker = bollard::Docker::connect_with_defaults().context("connect to daemon")?;

        let image_name = format!("{}:{}", cmd.project, git.version());

        // Build Docker image
        {
            let build_context_tar = tempfile::NamedTempFile::new()?;
            write_build_context(&project_src, build_context_tar.as_file())?;

            let mut contents = Vec::new();
            tokio::fs::File::open(&build_context_tar)
                .await
                .context("open docker tar")?
                .read_to_end(&mut contents)
                .await
                .context("read docker tar")?;

            const SIZE_MAX: usize = 1000 * 1000 * 1000; // 1gb
            if contents.len() > SIZE_MAX {
                return Err(anyhow::Error::msg(format!(
                    "Docker image tarball is {}, exceeding the limit.",
                    humansize::format_size(contents.len(), humansize::DECIMAL)
                )));
            } else {
                info!(
                    "Docker image tarball is {} bytes",
                    humansize::format_size(contents.len(), humansize::DECIMAL)
                );
            }

            let mut stream = docker.build_image(
                bollard::query_parameters::BuildImageOptionsBuilder::new()
                    .t(&image_name)
                    .build(),
                None,
                Some(body_full(contents.into())),
            );

            while let Some(build_log) = stream.next().await {
                match build_log {
                    Ok(output) => {
                        if let Some(stream) = output.stream {
                            info!("{}", stream);
                        }
                    }

                    Err(e) => {
                        error!(
                            "ANT-ERR-089: Error while building docker image: {}",
                            ant_library::errors::chain(&e)
                        );
                        return Err(Into::<anyhow::Error>::into(e)).context("docker build failed");
                    }
                }
            }
        }

        // Named by its contents, which docker-compose.yml then names: Compose recreates a container
        // whose image name changed, so a name per version would recreate every one each version.
        let built = {
            let id = docker
                .inspect_image(
                    &image_name,
                    None::<bollard::query_parameters::InspectImageOptions>,
                )
                .await
                .context("inspect the built image")?
                .id
                .context("the built image has no id")?;
            let tag: String = id.trim_start_matches("sha256:").chars().take(12).collect();
            docker
                .tag_image(
                    &image_name,
                    Some(
                        bollard::query_parameters::TagImageOptionsBuilder::new()
                            .repo(&cmd.project)
                            .tag(&tag)
                            .build(),
                    ),
                )
                .await
                .context("tag the built image")?;
            format!("{}:{tag}", cmd.project)
        };
        {
            let compose_path = tmp_packaging_dir.path().join("docker-compose.yml");
            let compose = tokio::fs::read_to_string(&compose_path).await?;
            tokio::fs::write(
                &compose_path,
                compose.replace(&format!("{{{{{IMAGE_VARIABLE}}}}}"), &built),
            )
            .await?;
        }

        // Save docker image
        {
            info!("... exporting docker image {built}");
            let image_path = tmp_packaging_dir.path().join("docker-image.tar");

            let mut stream = docker.export_image(
                &built,
                None::<bollard::query_parameters::ExportImageOptions>,
            );
            let mut file = tokio::fs::File::create_new(image_path)
                .await
                .context("create docker image")?;

            while let Some(chunk) = stream.next().await {
                let bytes = chunk?;
                file.write_all(&bytes)
                    .await
                    .context("write docker image chunk")?;
            }
        }
    }

    // manifest.json: Deprecated, old commit version.
    {
        let mut manifest =
            tokio::fs::File::create_new(tmp_packaging_dir.path().join("manifest.json"))
                .await
                .context("creating manifest.json")?;
        let content = ManifestFile {
            commit_number: git.head_number.to_string(),
        };
        let content = serde_json::to_string(&content)?;
        manifest
            .write_all(content.as_bytes())
            .await
            .context("writing manifest.json")?;
    }

    // VERSION: create client-side version file
    {
        let mut manifest = tokio::fs::File::create_new(tmp_packaging_dir.path().join("VERSION"))
            .await
            .context("creating VERSION")?;
        manifest
            .write_all(git.version().as_bytes())
            .await
            .context("writing VERSION")?;
    }

    // run.sh: Copy runtime file
    {
        let run_path = project_src.join(".anthill").join("run.sh");
        if std::fs::exists(&run_path)? {
            tokio::fs::copy(run_path, tmp_packaging_dir.path().join("run.sh"))
                .await
                .context("copying run.sh")?;

            let mut perms =
                std::fs::metadata(tmp_packaging_dir.path().join("run.sh"))?.permissions();
            perms.set_mode(perms.mode() | 0o111);
            std::fs::set_permissions(tmp_packaging_dir.path().join("run.sh"), perms)
                .context("setting run.sh executable")?;
        } else {
            return Err(anyhow::Error::msg("Project needs run.sh"));
        }
    }

    // tls.reload: beside run.sh, which ant-host-agent runs when the certificate changes.
    if let Some(reload) = anthill.tls.as_ref().and_then(|tls| tls.reload.as_ref()) {
        let source = project_src.join(".anthill").join(reload);
        let packed = tmp_packaging_dir.path().join(reload);
        tokio::fs::copy(&source, &packed)
            .await
            .with_context(|| format!("copying tls.reload {}", source.display()))?;
        let mut perms = std::fs::metadata(&packed)?.permissions();
        perms.set_mode(perms.mode() | 0o111);
        std::fs::set_permissions(&packed, perms).context("setting tls.reload executable")?;
    }

    // Migrations: a database's, at the path its anthill.json names, which ant-zookeeper applies
    // after each environment's deployment.
    {
        match &anthill.archetype {
            Some(AnthillArchetype::Postgres { migration_dir, .. }) => {
                let migrations_path = project_src.join(migration_dir);
                if !std::fs::exists(&migrations_path)? {
                    return Err(anyhow::anyhow!(
                        "Migrations directory not found: {}",
                        migrations_path.display()
                    ));
                }
                dircpy::copy_dir(
                    &migrations_path,
                    tmp_packaging_dir.path().join(migration_dir),
                )
                .context("copying migrations")?;
            }
            _ => {}
        }
    }

    if let Some(observability) = &anthill.observability {
        package_observability(
            &git.root,
            &project_src,
            observability,
            tmp_packaging_dir.path(),
        )
        .await?;
    }

    // // Copy systemd
    // {
    //     let systemd_path = project_src.join(format!("{}.service", cmd.project));
    //     if std::fs::exists(&systemd_path)? {
    //         tokio::fs::copy(
    //             systemd_path,
    //             tmp_packaging_dir
    //                 .path()
    //                 .join(format!("{}.service", cmd.project)),
    //         )
    //         .await
    //         .context("copying systemd")?;
    //     }
    // }

    // anthill.json: Copy anthill manifest
    {
        tokio::fs::copy(
            project_src.join("anthill.json"),
            tmp_packaging_dir.path().join("anthill.json"),
        )
        .await
        .context("copying anthill manifest")?;
    }

    // Create deployment file
    let deployment_file = {
        let registry_dir = git.root.join("build").join("registry");
        tokio::fs::create_dir_all(&registry_dir)
            .await
            .context("creating registry")?;

        info!("... building deployment file");

        let deployment_file = async_tempfile::TempFile::builder()
            .dir(&registry_dir)
            .prefix("depl")
            .create()
            .await?;

        {
            let path = deployment_file.file_path().to_owned();
            let file = std::fs::File::create(&path)?;

            let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
            let mut tar = tar::Builder::new(encoder);

            tar.append_dir_all(".", tmp_packaging_dir.path())?;
            tar.finish()?;

            let encoder = tar.into_inner()?;
            encoder.finish()?;
        }

        info!(
            "... deployment file size: {}",
            humansize::format_size(
                std::fs::metadata(&deployment_file.file_path())
                    .context("reading deployment file")?
                    .len(),
                humansize::DECIMAL
            )
        );

        deployment_file
    };

    Ok(deployment_file)
}

/// Writes the Docker build context of `project_src`, its files that git doesn't ignore, as a tar.
fn write_build_context(project_src: &Path, into: &std::fs::File) -> Result<(), anyhow::Error> {
    let mut tar_builder = tar::Builder::new(into);
    // Each file's contents and whether it runs, not when the checkout wrote it: COPY keeps a
    // file's time, so it would name another image.
    tar_builder.mode(tar::HeaderMode::Deterministic);
    let walker = ignore::WalkBuilder::new(project_src)
        .sort_by_file_name(|a, b| a.cmp(b))
        .build();

    for result in walker {
        let entry = result?;
        let path = entry.path();

        // Skip explicitly ignored paths or errors
        if !path.exists() {
            warn!("ANT-ERR-087: Ignoring {}", path.display());
            continue;
        }

        if path.is_file() {
            info!("Adding {}", path.display());
            let relative_path = pathdiff::diff_paths(path, project_src).unwrap();
            tar_builder.append_path_with_name(path, relative_path)?;
        } else if path.is_dir() {
        } else {
            warn!("ANT-ERR-088: Ignoring {}", path.display());
        }
    }
    tar_builder.finish().context("write build context tar")?;
    Ok(())
}

/// The files anthill.json's `observability` names, into the artifact at the same paths, where
/// ant-zookeeper reads them to put in Consul during the project's deploy. Each is checked against
/// the config of the service that loads it, which would refuse to start with a bad one, by its
/// `scripts/validate.sh <field> <file>`. Their tests are run by hand, like `cargo test`.
async fn package_observability(
    repository_root: &Path,
    project_src: &Path,
    observability: &AnthillObservability,
    dest: &Path,
) -> Result<(), anyhow::Error> {
    // Each file, its anthill.json field, and the project whose config loads it, which has the
    // script that checks it.
    let checked = [
        (&observability.log_metrics, "log_metrics", "ant-lumberjack"),
        (&observability.alerts, "alerts", "ant-monitor"),
        (
            &observability.metrics_scrape_jobs,
            "metrics_scrape_jobs",
            "ant-monitor",
        ),
    ];
    for (file, field, consumer) in checked {
        let Some(file) = file else {
            continue;
        };
        let path = project_src.join(file);
        info!("... validating {} for {consumer}", path.display());
        let validate = repository_root
            .join("projects")
            .join(consumer)
            .join("scripts")
            .join("validate.sh");
        let output = tokio::process::Command::new(&validate)
            .arg(field)
            .arg(&path)
            .output()
            .await
            .with_context(|| format!("run {}", validate.display()))?;
        if !output.status.success() {
            anyhow::bail!(
                "{file} doesn't fit {consumer}'s config:\n{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    for (file, _, _) in checked {
        let Some(file) = file else {
            continue;
        };
        let to = dest.join(file);
        if let Some(parent) = to.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::copy(project_src.join(file), &to)
            .await
            .with_context(|| format!("copy {file}"))?;
    }
    Ok(())
}

/// Refuses a database whose migrations leave a table unfit: without a primary key, which
/// ant-data-silo names each row by, or without created_at and updated_at, each `timestamp with
/// time zone not null default now()`, or without the trigger that moves updated_at on every update.
/// They're applied to an empty Postgres as ant-zookeeper applies them to a fleet's, so what's
/// checked is the tables they end with.
async fn refuse_unfit_tables(project: &str, migrations: &Path) -> Result<(), anyhow::Error> {
    let db = TestDatabase::new(project).await;
    let target = MigrationTarget::local(&db.config.host, db.config.port);
    apply_pending(&target, migrations)
        .await
        .with_context(|| format!("apply {}", migrations.display()))?;

    let client = connect(&target).await?;
    let unfit: Vec<String> = client
        .query(
            &format!(
                "with own as (
                   select c.oid, format('%I.%I', n.nspname, c.relname) as tbl from pg_class c
                   join pg_namespace n on n.oid = c.relnamespace
                   where {OWN_SCHEMAS} and c.relkind in ('r', 'p')
                 )
                 select tbl || ' has no primary key, which ant-data-silo names each row by'
                 from own
                 where not exists (
                   select 1 from pg_index i where i.indrelid = own.oid and i.indisprimary
                 )
                 union all
                 select tbl || ' has no ' || col.name
                   || ' timestamp with time zone not null default now()'
                 from own cross join (values ('created_at'), ('updated_at')) as col(name)
                 where not exists (
                   select 1 from pg_attribute a
                   join pg_attrdef d on d.adrelid = a.attrelid and d.adnum = a.attnum
                   where a.attrelid = own.oid and a.attname = col.name and not a.attisdropped
                     and a.atttypid = 'timestamptz'::regtype and a.attnotnull
                     and pg_get_expr(d.adbin, d.adrelid) = 'now()'
                 )
                 union all
                 -- tgtype's bits: 1 for each row, 2 before, 16 on update.
                 select tbl || ' has no trigger running set_updated_at() before each update'
                 from own
                 where not exists (
                   select 1 from pg_trigger t join pg_proc p on p.oid = t.tgfoid
                   where t.tgrelid = own.oid and p.proname = 'set_updated_at'
                     and t.tgtype & 19 = 19 and t.tgenabled <> 'D'
                 )
                 order by 1"
            ),
            &[],
        )
        .await
        .context("read the unfit tables")?
        .iter()
        .map(|row| row.get(0))
        .collect();
    // Closed before the throwaway database stops with this function.
    client.close().await;
    if !unfit.is_empty() {
        anyhow::bail!(
            "{project}'s migrations leave tables unfit:\n  {}",
            unfit.join("\n  ")
        );
    }
    Ok(())
}

/// Refuses a database's build without the hand its hand container runs, `ant-db-hand` beside its
/// docker-compose.yml, as ant-base-db's `make hand` puts it.
fn refuse_database_without_hand(build_output_dir: &Path) -> Result<(), anyhow::Error> {
    anyhow::ensure!(
        build_output_dir.join("ant-db-hand").is_file(),
        "a database ships its hand, but {} has no ant-db-hand: its Makefile's release runs \
         `make -C ../ant-base-db hand HAND_OUTPUT_DIR=...`",
        build_output_dir.display()
    );
    Ok(())
}

/// The glibc of Ubuntu 22.04, which every host runs. A binary linked against a newer one fails to
/// start there, and the deploy only finds out when the service doesn't come up.
const HOSTS_GLIBC: (u32, u32) = (2, 35);

/// Refuses a build whose binaries need a glibc newer than the hosts'. A binary names each glibc
/// version it needs, like GLIBC_2.38, in its dynamic string table.
fn refuse_newer_glibc(build_output_dir: &Path) -> Result<(), anyhow::Error> {
    const ELF_MAGIC: &[u8] = b"\x7fELF";
    const PREFIX: &[u8] = b"GLIBC_";

    let mut newer = Vec::new();
    let mut dirs = vec![build_output_dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).with_context(|| format!("read {}", dir.display()))? {
            let path = entry?.path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let bytes = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
            if !bytes.starts_with(ELF_MAGIC) {
                continue;
            }
            let needed = bytes
                .windows(PREFIX.len())
                .enumerate()
                .filter(|(_, window)| *window == PREFIX)
                .filter_map(|(start, _)| {
                    let version: String = bytes[start + PREFIX.len()..]
                        .iter()
                        .take_while(|b| b.is_ascii_digit() || **b == b'.')
                        .map(|b| *b as char)
                        .collect();
                    let mut parts = version.split('.').map(str::parse::<u32>);
                    match (parts.next(), parts.next()) {
                        (Some(Ok(major)), Some(Ok(minor))) => Some((major, minor)),
                        _ => None,
                    }
                })
                .max();
            if let Some(needed) = needed.filter(|needed| *needed > HOSTS_GLIBC) {
                newer.push(format!(
                    "{} needs GLIBC_{}.{}",
                    path.strip_prefix(build_output_dir)
                        .unwrap_or(&path)
                        .display(),
                    needed.0,
                    needed.1
                ));
            }
        }
    }

    if !newer.is_empty() {
        anyhow::bail!(
            "the hosts have glibc {}.{}: {}",
            HOSTS_GLIBC.0,
            HOSTS_GLIBC.1,
            newer.join(", ")
        );
    }
    Ok(())
}

#[cfg(test)]
mod test {
    use std::path::{Path, PathBuf};

    use anthill_manifest::AnthillObservability;

    use super::{
        package_observability, refuse_database_without_hand, refuse_newer_glibc,
        refuse_unfit_tables,
    };

    fn repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn observability(log_metrics: &str) -> AnthillObservability {
        AnthillObservability {
            log_metrics: Some(log_metrics.to_string()),
            alerts: None,
            metrics_scrape_jobs: None,
        }
    }

    /// The artifact holds the log metrics at the path anthill.json names, where ant-zookeeper reads
    /// them.
    #[tokio::test]
    async fn package_observability_packs_the_log_metrics() {
        let (project, dest) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let log_metrics = "transforms:\n  mine:\n    type: filter\n    inputs: [\"labeled\"]\n    condition: \"true\"\n";
        std::fs::create_dir(project.path().join("obs")).unwrap();
        std::fs::write(project.path().join("obs/log-metrics.yaml"), log_metrics).unwrap();

        package_observability(
            &repository_root(),
            project.path(),
            &observability("obs/log-metrics.yaml"),
            dest.path(),
        )
        .await
        .unwrap();

        assert_eq!(
            std::fs::read_to_string(dest.path().join("obs/log-metrics.yaml")).unwrap(),
            log_metrics
        );
    }

    /// Log metrics that don't fit ant-lumberjack's config would stop it from starting, they never
    /// leave the build.
    #[tokio::test]
    async fn package_observability_refuses_invalid_log_metrics() {
        let (project, dest) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(
            project.path().join("log-metrics.yaml"),
            "transforms:\n  mine:\n    type: filter\n    inputs: [\"nope\"]\n    condition: \"true\"\n",
        )
        .unwrap();

        let err = package_observability(
            &repository_root(),
            project.path(),
            &observability("log-metrics.yaml"),
            dest.path(),
        )
        .await
        .unwrap_err();

        assert!(format!("{err:#}").contains("log-metrics.yaml"), "{err:#}");
        assert!(!dest.path().join("log-metrics.yaml").exists());
    }

    /// Rules Prometheus can't load would stop it from starting, they never leave the build.
    #[tokio::test]
    async fn package_observability_refuses_invalid_alerts() {
        let (project, dest) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(
            project.path().join("alerts.yaml"),
            "groups:\n  - name: mine\n    rules:\n      - alert: Broken\n        expr: rate(up[\n",
        )
        .unwrap();

        let err = package_observability(
            &repository_root(),
            project.path(),
            &AnthillObservability {
                log_metrics: None,
                alerts: Some("alerts.yaml".to_string()),
                metrics_scrape_jobs: None,
            },
            dest.path(),
        )
        .await
        .unwrap_err();

        assert!(format!("{err:#}").contains("alerts.yaml"), "{err:#}");
        assert!(!dest.path().join("alerts.yaml").exists());
    }

    fn metrics_scrape_jobs(path: &str) -> AnthillObservability {
        AnthillObservability {
            log_metrics: None,
            alerts: None,
            metrics_scrape_jobs: Some(path.to_string()),
        }
    }

    /// The artifact holds the scrape jobs at the path anthill.json names, where ant-zookeeper
    /// reads them.
    #[tokio::test]
    async fn package_observability_packs_the_metrics_scrape_jobs() {
        let (project, dest) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let jobs = "scrape_configs:\n  - job_name: mine\n    consul_sd_configs:\n      - server: \"${CONSUL_ADDRESS}\"\n";
        std::fs::write(project.path().join("metrics-scrape-jobs.yaml"), jobs).unwrap();

        package_observability(
            &repository_root(),
            project.path(),
            &metrics_scrape_jobs("metrics-scrape-jobs.yaml"),
            dest.path(),
        )
        .await
        .unwrap();

        assert_eq!(
            std::fs::read_to_string(dest.path().join("metrics-scrape-jobs.yaml")).unwrap(),
            jobs
        );
    }

    /// Jobs Prometheus can't load would stop it from reloading, they never leave the build.
    #[tokio::test]
    async fn package_observability_refuses_invalid_metrics_scrape_jobs() {
        let (project, dest) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(
            project.path().join("metrics-scrape-jobs.yaml"),
            "scrape_configs:\n  - job_name: mine\n    scrape_interval: often\n",
        )
        .unwrap();

        let err = package_observability(
            &repository_root(),
            project.path(),
            &metrics_scrape_jobs("metrics-scrape-jobs.yaml"),
            dest.path(),
        )
        .await
        .unwrap_err();

        assert!(
            format!("{err:#}").contains("metrics-scrape-jobs.yaml"),
            "{err:#}"
        );
        assert!(!dest.path().join("metrics-scrape-jobs.yaml").exists());
    }

    /// A binary's needed glibc versions are named in its dynamic string table, like a linker
    /// writes them.
    fn elf_needing(versions: &[&str]) -> Vec<u8> {
        let mut elf = b"\x7fELF\x02\x01\x01\0".to_vec();
        for version in versions {
            elf.extend_from_slice(version.as_bytes());
            elf.push(0);
        }
        elf
    }

    /// A database's hand container runs the ant-db-hand its installation ships: without one, the
    /// hand never starts and the database is never backed up.
    /// A checkout's files have the time it wrote them: a database's image, named by its contents,
    /// would change with each checkout, and Compose would restart its Postgres.
    #[test]
    fn write_build_context_is_the_same_for_the_same_files_written_at_other_times() {
        let contexts: Vec<Vec<u8>> = [1_000_000, 2_000_000]
            .into_iter()
            .map(|written| {
                let dir = tempfile::tempdir().unwrap();
                std::fs::create_dir(dir.path().join("migrations")).unwrap();
                for name in ["Dockerfile", "migrations/001.sql"] {
                    let file = std::fs::File::create(dir.path().join(name)).unwrap();
                    std::io::Write::write_all(&mut &file, name.as_bytes()).unwrap();
                    file.set_modified(
                        std::time::UNIX_EPOCH + std::time::Duration::from_secs(written),
                    )
                    .unwrap();
                }
                let context = tempfile::NamedTempFile::new().unwrap();
                super::write_build_context(dir.path(), context.as_file()).unwrap();
                std::fs::read(context.path()).unwrap()
            })
            .collect();

        assert!(contexts[0] == contexts[1], "the contexts differ");
    }

    #[test]
    fn refuse_database_without_hand_refuses_an_output_without_ant_db_hand() {
        let dir = tempfile::tempdir().unwrap();

        let err = refuse_database_without_hand(dir.path()).unwrap_err();

        assert!(format!("{err:#}").contains("ant-db-hand"), "{err:#}");
    }

    #[test]
    fn refuse_database_without_hand_accepts_an_output_with_ant_db_hand() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ant-db-hand"), elf_needing(&["GLIBC_2.17"])).unwrap();

        refuse_database_without_hand(dir.path()).unwrap();
    }

    /// The hosts run Ubuntu 22.04, a binary needing a newer glibc doesn't start there.
    #[test]
    fn refuse_newer_glibc_refuses_a_binary_needing_glibc_past_2_35() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        std::fs::write(
            dir.path().join("bin/ant-backing-it-up"),
            elf_needing(&["GLIBC_2.17", "GLIBC_2.38", "GLIBC_PRIVATE"]),
        )
        .unwrap();

        let err = refuse_newer_glibc(dir.path()).unwrap_err();

        assert!(format!("{err:#}").contains("ant-backing-it-up"), "{err:#}");
        assert!(format!("{err:#}").contains("GLIBC_2.38"), "{err:#}");
    }

    #[test]
    fn refuse_newer_glibc_accepts_binaries_needing_glibc_2_35_or_older() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("ant-on-the-web"),
            elf_needing(&["GLIBC_2.4", "GLIBC_2.35"]),
        )
        .unwrap();
        // Only binaries load glibc, a file that names a version is not one.
        std::fs::write(dir.path().join("Dockerfile"), "# needs GLIBC_2.39\n").unwrap();

        refuse_newer_glibc(dir.path()).unwrap();
    }

    /// Migrations in a directory of their own, each recording itself as a database's do.
    fn migrations(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, sql) in files {
            std::fs::write(dir.path().join(name), sql).unwrap();
        }
        dir
    }

    /// What every table needs besides its key, and the function its trigger calls, as each
    /// database's migrations write them.
    const TIMESTAMPS: &str = "created_at timestamp with time zone not null default now(),
         updated_at timestamp with time zone not null default now()";

    const MIGRATION_TABLE: &str = "BEGIN;
         create function set_updated_at() returns trigger as $$
         begin
           new.updated_at = now();
           return new;
         end;
         $$ language plpgsql;
         create table migration (
           migration_seq serial primary key,
           migration_label text not null,
           created_at timestamp with time zone not null default now(),
           updated_at timestamp with time zone not null default now()
         );
         create trigger set_updated_at before update on migration
           for each row execute function set_updated_at();
         insert into migration (migration_label) values ('bootstrap');
         COMMIT;";

    /// A migration adding a `visit` table with `columns`, and the updated_at trigger unless
    /// `trigger` is false.
    fn visit(columns: &str, trigger: bool) -> String {
        let trigger = if trigger {
            "create trigger set_updated_at before update on visit
               for each row execute function set_updated_at();"
        } else {
            ""
        };
        format!(
            "BEGIN;
             create table visit ({columns});
             {trigger}
             insert into migration (migration_label) values ('visit');
             COMMIT;"
        )
    }

    /// ant-data-silo names a row by its table's primary key, so a database leaving a table
    /// without one isn't built.
    #[tokio::test]
    async fn refuse_unfit_tables_refuses_a_table_without_a_primary_key() {
        let dir = migrations(&[
            ("001_bootstrap.sql", MIGRATION_TABLE),
            ("002_visit.sql", &visit(&format!("path text, {TIMESTAMPS}"), true)),
        ]);

        let err = refuse_unfit_tables("ant-data-farm", dir.path())
            .await
            .unwrap_err();

        assert!(format!("{err:#}").contains("visit"), "{err:#}");
        assert!(format!("{err:#}").contains("primary key"), "{err:#}");
    }

    /// Every row says when it was made, so a table without created_at isn't built.
    #[tokio::test]
    async fn refuse_unfit_tables_refuses_a_table_without_created_at() {
        let dir = migrations(&[
            ("001_bootstrap.sql", MIGRATION_TABLE),
            (
                "002_visit.sql",
                &visit(
                    "path text primary key,
                     updated_at timestamp with time zone not null default now()",
                    true,
                ),
            ),
        ]);

        let err = refuse_unfit_tables("ant-data-farm", dir.path())
            .await
            .unwrap_err();

        assert!(format!("{err:#}").contains("visit"), "{err:#}");
        assert!(format!("{err:#}").contains("created_at"), "{err:#}");
    }

    /// Every row says when it last changed, so a table without updated_at isn't built.
    #[tokio::test]
    async fn refuse_unfit_tables_refuses_a_table_without_updated_at() {
        let dir = migrations(&[
            ("001_bootstrap.sql", MIGRATION_TABLE),
            (
                "002_visit.sql",
                &visit(
                    "path text primary key,
                     created_at timestamp with time zone not null default now()",
                    false,
                ),
            ),
        ]);

        let err = refuse_unfit_tables("ant-data-farm", dir.path())
            .await
            .unwrap_err();

        assert!(format!("{err:#}").contains("visit"), "{err:#}");
        assert!(format!("{err:#}").contains("updated_at"), "{err:#}");
    }

    /// A created_at a row can leave empty, or that has no time zone, doesn't say when the row
    /// was made.
    #[tokio::test]
    async fn refuse_unfit_tables_refuses_a_created_at_without_a_zone_or_default() {
        let dir = migrations(&[
            ("001_bootstrap.sql", MIGRATION_TABLE),
            (
                "002_visit.sql",
                &visit(
                    "path text primary key,
                     created_at timestamp,
                     updated_at timestamp with time zone not null default now()",
                    true,
                ),
            ),
        ]);

        let err = refuse_unfit_tables("ant-data-farm", dir.path())
            .await
            .unwrap_err();

        assert!(format!("{err:#}").contains("created_at"), "{err:#}");
    }

    /// updated_at is only true if every update moves it, which the trigger does whatever the
    /// query names, so a table without the trigger isn't built.
    #[tokio::test]
    async fn refuse_unfit_tables_refuses_a_table_without_the_updated_at_trigger() {
        let dir = migrations(&[
            ("001_bootstrap.sql", MIGRATION_TABLE),
            (
                "002_visit.sql",
                &visit(&format!("path text primary key, {TIMESTAMPS}"), false),
            ),
        ]);

        let err = refuse_unfit_tables("ant-data-farm", dir.path())
            .await
            .unwrap_err();

        assert!(format!("{err:#}").contains("visit"), "{err:#}");
        assert!(format!("{err:#}").contains("set_updated_at"), "{err:#}");
    }

    /// What's built is where the migrations end: what a later migration adds to a table, it has.
    #[tokio::test]
    async fn refuse_unfit_tables_accepts_what_a_later_migration_adds() {
        let dir = migrations(&[
            ("001_bootstrap.sql", MIGRATION_TABLE),
            ("002_visit.sql", &visit("path text", false)),
            (
                "003_visit_fit.sql",
                "BEGIN;
                 alter table visit
                   add column visit_id uuid primary key default gen_random_uuid(),
                   add column created_at timestamp with time zone not null default now(),
                   add column updated_at timestamp with time zone not null default now();
                 create trigger set_updated_at before update on visit
                   for each row execute function set_updated_at();
                 insert into migration (migration_label) values ('visit-fit');
                 COMMIT;",
            ),
        ]);

        refuse_unfit_tables("ant-data-farm", dir.path())
            .await
            .unwrap();
    }

}
