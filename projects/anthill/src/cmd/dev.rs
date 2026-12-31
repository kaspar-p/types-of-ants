use anthill_manifest::{AnthillArchetype, AnthillManifest};
use anyhow::Context;
use clap_complete::engine::ArgValueCompleter;

use std::{path::Path, path::PathBuf, time::Duration};

use crate::cmd::tool::scenario::migrate_dev;
use crate::complete::complete_projects;
use crate::dev_processes::{DevProcess, DevProcesses};
use crate::git::GitState;
use crate::procs;

#[derive(clap::Args)]
pub struct DevCmd {
    #[arg(add = ArgValueCompleter::new(complete_projects))]
    project: String,

    /// Runs the project's release build, the one it deploys, still with dev's secrets, ports and
    /// Consul. A project whose dev run is already its release build runs as it would without.
    #[arg(long)]
    release: bool,

    /// Where this run's output goes, given by the `ah dev` that started it for another project.
    #[arg(long, hide = true)]
    log: Option<PathBuf>,

    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<String>,
}

pub async fn dev(cmd: DevCmd) -> Result<(), anyhow::Error> {
    let repo_root = GitState::new().context("failed to find git root")?.root;

    let project_dir = repo_root.join("projects").join(&cmd.project);
    let manifest = AnthillManifest::from_file(&project_dir.join("anthill.json"))
        .context(format!("no anthill.json for project {}", cmd.project))?;

    let secrets_dev_dir = repo_root.join("secrets").join("dev");
    let missing: Vec<_> = manifest
        .secrets
        .iter()
        .map(|s| secrets_dev_dir.join(ant_library::secret::file_name(&s.name)))
        .filter(|p| !p.exists())
        .collect();
    if !missing.is_empty() {
        let list = missing
            .iter()
            .map(|p| format!("  {}", p.display()))
            .collect::<Vec<_>>()
            .join("\n");
        anyhow::bail!(
            "{} requires dev secrets that don't exist yet:\n{}\n\nCreate them once before running `ah dev {}`.",
            cmd.project,
            list,
            cmd.project
        );
    }

    let env = dev_env(&repo_root, &cmd.project, &manifest, cmd.release)?;

    let processes = DevProcesses::new(repo_root.join("dev-fs").join("processes"));
    let key = DevProcesses::key(&cmd.project, &cmd.args);
    if let Some(running) = processes.running(&key, &cmd.project) {
        anyhow::bail!(
            "{key} is already running, as pid {}{}. Stop it with `kill -INT -{}`.",
            running.pid,
            running
                .log
                .map(|log| format!(", its output in {}", log.display()))
                .unwrap_or_default(),
            running.pid
        );
    }

    start_dependencies(&repo_root.join("projects"), &processes, &cmd.project).await?;

    let _claim = processes.claim(
        &key,
        &DevProcess {
            pid: std::process::id(),
            log: cmd.log,
        },
    )?;
    let migrating = is_database(&manifest).then(|| {
        let project_dir = project_dir.clone();
        tokio::spawn(async move {
            if let Err(e) = migrate_when_listening(&project_dir).await {
                eprintln!("ANT-ERR-233: {}'s migrations: {e:#}", project_dir.display());
            }
        })
    });
    let ran = procs::spawn_and_wait(&project_dir, &manifest, &env, &cmd.args).await;
    if let Some(migrating) = migrating {
        migrating.abort();
    }
    ran
}

/// A database's image has no migrations: its dev database is migrated as it would be deployed.
fn is_database(manifest: &AnthillManifest) -> bool {
    matches!(manifest.archetype, Some(AnthillArchetype::Postgres { .. }))
}

/// Applies the database at `project_dir`'s pending migrations once it listens on its primary port.
async fn migrate_when_listening(project_dir: &Path) -> Result<(), anyhow::Error> {
    let manifest = AnthillManifest::from_file(&project_dir.join("anthill.json"))?;
    let port = manifest
        .ports
        .and_then(|p| p.primary)
        .context("a database has a primary port")?;
    let started = std::time::Instant::now();
    while !listening(port).await {
        anyhow::ensure!(
            started.elapsed() < DEPENDENCY_START_TIMEOUT,
            "didn't listen on port {port} within {} minutes",
            DEPENDENCY_START_TIMEOUT.as_secs() / 60
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    migrate_dev(project_dir).await
}

/// The environment `ah dev` runs `project`'s dev.sh in: secrets/dev/build.cfg, and the project's
/// own ports from its anthill.json, which it's also registered in Consul with.
fn dev_env(
    repo_root: &Path,
    project: &str,
    manifest: &AnthillManifest,
    release: bool,
) -> Result<std::collections::HashMap<String, String>, anyhow::Error> {
    let secrets_dev_dir = repo_root.join("secrets").join("dev");
    let mut env = ant_library::env::env_vars_to_map(&secrets_dev_dir.join("build.cfg"))
        .context("failed to read secrets/dev/build.cfg")?;

    env.extend(manifest.to_port_env_vars());
    env.insert(
        "TYPESOFANTS_SECRET_DIR".to_string(),
        secrets_dev_dir.to_string_lossy().into_owned(),
    );
    // Each dev.sh builds the way its Makefile's target of the same name does.
    env.insert(
        "BUILD_MODE".to_string(),
        if release { "release" } else { "debug" }.to_string(),
    );
    env.insert(
        "PERSIST_DIR".to_string(),
        repo_root
            .join("projects")
            .join(project)
            .join("dev-fs")
            .to_string_lossy()
            .into_owned(),
    );
    Ok(env)
}

/// How long a dependency has to listen on its port, from its first build on.
const DEPENDENCY_START_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Starts each project `project` depends on that isn't running yet, each as an `ah dev` of its
/// own in a process group of its own, so the terminal's Ctrl+C stops `project` and leaves them
/// running. Each is waited on until it listens on its primary port, if it has one.
async fn start_dependencies(
    projects_dir: &Path,
    processes: &DevProcesses,
    project: &str,
) -> Result<(), anyhow::Error> {
    let manifest_of =
        |p: &str| AnthillManifest::from_file(&projects_dir.join(p).join("anthill.json"));
    let order = start_order(project, |p| Ok(manifest_of(p)?.dependencies))?;

    for dependency in order {
        let key = DevProcesses::key(&dependency, &[]);
        if let Some(running) = processes.running(&key, &dependency) {
            eprintln!("{dependency} is already running, as pid {}", running.pid);
            continue;
        }

        let port = manifest_of(&dependency)?.ports.and_then(|p| p.primary);
        if let Some(port) = port {
            if listening(port).await {
                eprintln!("{dependency} is already running outside of ah dev, on port {port}");
                continue;
            }
        }

        let log = processes.log_path(&key);
        std::fs::create_dir_all(log.parent().expect("a log is in a directory"))?;
        let out = std::fs::File::create(&log)
            .with_context(|| format!("failed to create {}", log.display()))?;
        let mut child = tokio::process::Command::new(std::env::current_exe()?)
            .arg("dev")
            .arg("--log")
            .arg(&log)
            .arg(&dependency)
            .stdin(std::process::Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(out)
            .process_group(0)
            .spawn()
            .with_context(|| format!("failed to start {dependency}"))?;
        let pid = child.id().unwrap_or_default();
        eprintln!(
            "started {dependency} as pid {pid}, its output in {}, stopped with `kill -INT -{pid}`",
            log.display()
        );

        let Some(port) = port else {
            continue;
        };
        eprintln!("waiting for {dependency} to listen on port {port}...");
        let dependency_dir = projects_dir.join(&dependency);
        let started = std::time::Instant::now();
        while !listening(port).await {
            if let Some(status) = child.try_wait()? {
                anyhow::bail!(
                    "{dependency} exited ({status}) before listening on port {port}, its output is in {}",
                    log.display()
                );
            }
            if started.elapsed() > DEPENDENCY_START_TIMEOUT {
                anyhow::bail!(
                    "{dependency} didn't listen on port {port} within {} minutes, its output is in {}",
                    DEPENDENCY_START_TIMEOUT.as_secs() / 60,
                    log.display()
                );
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        // Its own `ah dev` migrates it too: whichever is second waits for the first.
        if is_database(&manifest_of(&dependency)?) {
            eprintln!("waiting for {dependency}'s migrations...");
            migrate_dev(&dependency_dir).await?;
        }
    }

    Ok(())
}

async fn listening(port: u16) -> bool {
    matches!(
        tokio::time::timeout(
            Duration::from_millis(200),
            tokio::net::TcpStream::connect(("127.0.0.1", port))
        )
        .await,
        Ok(Ok(_))
    )
}

/// The projects to start before `project`, every one it depends on, through those it depends on,
/// each once and after its own, as `dependencies_of` names each one's.
pub fn start_order(
    project: &str,
    dependencies_of: impl Fn(&str) -> Result<Vec<String>, anyhow::Error>,
) -> Result<Vec<String>, anyhow::Error> {
    fn visit(
        project: &str,
        dependencies_of: &impl Fn(&str) -> Result<Vec<String>, anyhow::Error>,
        path: &mut Vec<String>,
        order: &mut Vec<String>,
    ) -> Result<(), anyhow::Error> {
        if path.iter().any(|p| p == project) {
            anyhow::bail!(
                "dependencies go in a cycle: {} -> {project}",
                path.join(" -> ")
            );
        }
        if order.iter().any(|p| p == project) {
            return Ok(());
        }

        path.push(project.to_string());
        for dependency in dependencies_of(project)
            .with_context(|| format!("failed to read {project}'s dependencies"))?
        {
            visit(&dependency, dependencies_of, path, order)?;
        }
        path.pop();
        order.push(project.to_string());
        Ok(())
    }

    let mut order = Vec::new();
    visit(project, &dependencies_of, &mut Vec::new(), &mut order)?;
    // The last is the project itself, which isn't its own dependency.
    order.pop();
    Ok(order)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use clap::Parser;

    use anthill_manifest::{AnthillBuild, AnthillManifest};

    use super::{dev_env, start_order, DevCmd};

    fn graph(edges: &[(&str, &[&str])]) -> impl Fn(&str) -> Result<Vec<String>, anyhow::Error> {
        let edges: HashMap<String, Vec<String>> = edges
            .iter()
            .map(|(p, deps)| (p.to_string(), deps.iter().map(|d| d.to_string()).collect()))
            .collect();
        move |p| Ok(edges.get(p).cloned().unwrap_or_default())
    }

    #[test]
    fn start_order_starts_dependencies_before_their_dependents() {
        let order = start_order(
            "ant-looking-pretty",
            graph(&[
                ("ant-looking-pretty", &["ant-matchmaker", "ant-on-the-web"]),
                ("ant-on-the-web", &["ant-matchmaker", "ant-data-farm"]),
            ]),
        )
        .unwrap();

        assert_eq!(
            order,
            vec!["ant-matchmaker", "ant-data-farm", "ant-on-the-web"]
        );
    }

    #[test]
    fn start_order_is_empty_without_dependencies() {
        let order = start_order("ant-matchmaker", graph(&[])).unwrap();

        assert!(order.is_empty(), "{order:?}");
    }

    #[test]
    fn start_order_refuses_a_cycle() {
        let err = start_order(
            "ant-a",
            graph(&[
                ("ant-a", &["ant-b"]),
                ("ant-b", &["ant-c"]),
                ("ant-c", &["ant-a"]),
            ]),
        )
        .unwrap_err();

        assert!(
            format!("{err:#}").contains("ant-a -> ant-b -> ant-c -> ant-a"),
            "{err:#}"
        );
    }

    /// Every project's dependencies are projects `ah dev` can run, none of them through a cycle.
    #[test]
    fn every_projects_dependencies_can_be_started() {
        let root = crate::git::GitState::new().unwrap().root;
        let projects = root.join("projects");
        for entry in std::fs::read_dir(&projects).unwrap() {
            let manifest_path = entry.unwrap().path().join("anthill.json");
            if !manifest_path.exists() {
                continue;
            }
            let manifest = anthill_manifest::AnthillManifest::from_file(&manifest_path).unwrap();

            let order = start_order(&manifest.project, |p| {
                let dir = projects.join(p);
                anyhow::ensure!(
                    p == manifest.project || dir.join(".anthill").join("dev.sh").exists(),
                    "{p} has no .anthill/dev.sh"
                );
                Ok(
                    anthill_manifest::AnthillManifest::from_file(&dir.join("anthill.json"))?
                        .dependencies,
                )
            });

            assert!(
                order.is_ok(),
                "{}: {:#}",
                manifest.project,
                order.unwrap_err()
            );
        }
    }

    fn parse(line: &[&str]) -> DevCmd {
        match crate::Cli::try_parse_from(line).unwrap() {
            crate::Cli::Dev(cmd) => cmd,
            _ => panic!("not ah dev"),
        }
    }

    #[test]
    fn dev_release_after_the_project_runs_its_release_build() {
        let cmd = parse(&["ah", "dev", "ant-on-the-web", "--release"]);

        assert!(cmd.release);
        assert!(cmd.args.is_empty(), "{:?}", cmd.args);
    }

    #[test]
    fn dev_release_with_args_for_dev_sh() {
        let cmd = parse(&["ah", "dev", "ant-matchmaker", "--release", "client"]);

        assert!(cmd.release);
        assert_eq!(cmd.args, vec!["client"]);
    }

    /// The `ah dev` that starts a dependency tells it where its output goes, ahead of the project.
    #[test]
    fn dev_log_is_read_before_the_project() {
        let cmd = parse(&[
            "ah",
            "dev",
            "--log",
            "/tmp/ant-matchmaker.log",
            "ant-matchmaker",
        ]);

        assert_eq!(cmd.project, "ant-matchmaker");
        assert_eq!(cmd.log, Some("/tmp/ant-matchmaker.log".into()));
        assert!(cmd.args.is_empty(), "{:?}", cmd.args);
    }

    /// A project's dev.sh reads its own flags, like ant-archive-db's --reset.
    #[test]
    fn dev_other_flags_reach_dev_sh() {
        let cmd = parse(&["ah", "dev", "ant-archive-db", "--reset"]);

        assert!(!cmd.release);
        assert_eq!(cmd.args, vec!["--reset"]);
    }

    /// Each Docker project's dev.sh renders its own docker-compose.yml with `mo --fail-not-set`,
    /// from what `ah dev` gives it and what dev.sh itself sets: where it keeps its data, its
    /// secrets, its version and its image.
    #[test]
    fn dev_defines_every_variable_each_docker_projects_compose_names() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let projects = root.join("projects");

        let mut checked = 0;
        for entry in std::fs::read_dir(&projects).unwrap() {
            let project_dir = entry.unwrap().path();
            let manifest_path = project_dir.join("anthill.json");
            if !manifest_path.exists() {
                continue;
            }
            let manifest = AnthillManifest::from_file(&manifest_path).unwrap();
            // Without a dev.sh, like ant-naming-domains, `ah dev` never renders it.
            if !matches!(manifest.build, AnthillBuild::Docker)
                || !project_dir.join(".anthill/dev.sh").exists()
            {
                continue;
            }
            let project = manifest.project.clone();
            let compose = std::fs::read_to_string(project_dir.join("docker-compose.yml"))
                .unwrap_or_else(|e| {
                    panic!(
                        "{project}'s docker-compose.yml: {}",
                        ant_library::errors::chain(&e)
                    )
                });
            let env = dev_env(&root, &project, &manifest, false).unwrap();

            let undefined: std::collections::BTreeSet<&str> = compose
                .split("{{")
                .skip(1)
                .filter_map(|rest| rest.split_once("}}").map(|(name, _)| name.trim()))
                .filter(|name| !["PERSIST_DIR", "SECRETS_DIR", "VERSION", "IMAGE"].contains(name))
                .filter(|name| !env.contains_key(*name))
                .collect();

            assert!(undefined.is_empty(), "{project}: {undefined:?}");
            checked += 1;
        }
        assert!(checked > 0, "no Docker projects found");
    }
}
