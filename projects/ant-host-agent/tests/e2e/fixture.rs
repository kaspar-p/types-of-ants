use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
    time::{Duration, Instant},
};

use ant_host_agent::routes::service::{EnableServiceRequest, InstallServiceRequest};
use ant_library::{
    identity::{self, CERTIFICATE_FILE, KEY_FILE, NOTARY_AGENT_SERVICE_ID, ROOTS_FILE},
    tls::Files,
};
use ant_library_test::tls_fixture::Ca;
use anthill_manifest::AnthillManifest;
use flate2::{write::GzEncoder, Compression};
use reqwest::StatusCode;
use tempfile::TempDir;
use testcontainers::{
    core::{CgroupnsMode, ContainerPort, ExecCommand, Mount},
    runners::AsyncRunner,
    ContainerAsync, GenericImage, ImageExt,
};

const IMAGE: &str = "ant-host-agent-e2e";
const SERVICE: &str = "ant-host-agent";
const INSTALL_ROOT: &str = "/home/ant/service";
/// The agent's port, from its anthill.json.
const PORT: u16 = 3232;
/// Where a temporary agent listens while it installs the host's first real one.
const BOOTSTRAP_PORT: u16 = 3299;
/// The host's name in its certificate, machine.e2e.
const HOST: &str = "e2e";
/// Where the fake spiffe-helper copies the host's identity from.
pub const ISSUED: &str = "/opt/identity";

/// spiffe-helper as an identity unit runs it, `-config <file>`: it writes the identity the test's
/// CA issued into the config's cert_dir, runs its cmd with its cmd_args, then stays, as
/// spiffe-helper does in daemon mode. The host has no spire-agent to ask.
const FAKE_SPIFFE_HELPER: &str = r#"#!/bin/sh
set -eu
setting() { sed -n "s/^$1 = \"\(.*\)\"$/\1/p" "$2"; }
dir=$(setting cert_dir "$2")
mkdir -p "$dir"
cp /opt/identity/cert.pem /opt/identity/roots.pem /opt/identity/key.pem "$dir/"
$(setting cmd "$2") $(setting cmd_args "$2")
exec sleep infinity
"#;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The binaries of this crate built for the docker daemon's Linux, and the image, once per run.
struct Build {
    /// Where the Linux binaries are.
    out_dir: PathBuf,
    /// The ELF machine of another architecture, to build an artifact that can't run here.
    foreign_machine: u16,
}

fn build() -> &'static Build {
    static BUILD: OnceLock<Build> = OnceLock::new();
    BUILD.get_or_init(|| {
        let arch = run(Command::new("docker").args(["version", "--format", "{{.Server.Arch}}"]));
        // e_machine values from the ELF spec.
        let foreign_machine = match arch.trim() {
            "arm64" => 0x3e,
            "amd64" => 0xb7,
            other => panic!("no e2e build for a docker daemon on {other}"),
        };
        // Built in a container of the daemon's own architecture: cross would emulate x86_64 on an
        // arm64 Mac, many times slower. Bullseye's glibc is older than the hosts' Ubuntu 22.04, so
        // what it links runs there. Its own target directory and registry keep rebuilds small.
        let root = manifest_dir().join("../..").canonicalize().unwrap();
        let out = root.join("target").join("e2e");
        std::fs::create_dir_all(&out).unwrap();
        run(Command::new("docker").args([
            "run",
            "--rm",
            "-v",
            &format!("{}:/src", root.display()),
            "-v",
            "ant-host-agent-e2e-cargo:/usr/local/cargo/registry",
            "-v",
            &format!("{}:/target", out.display()),
            "-e",
            "CARGO_TARGET_DIR=/target",
            "-w",
            "/src",
            "rust:1.98-bullseye",
            "cargo",
            "build",
            "-p",
            SERVICE,
            "-p",
            "ant-bouncer",
            "-p",
            "ant-identity",
        ]));
        run(Command::new("docker").args([
            "build",
            "--quiet",
            "--tag",
            &format!("{IMAGE}:latest"),
            &manifest_dir().join("tests/e2e").to_string_lossy(),
        ]));
        Build {
            out_dir: out.join("debug"),
            foreign_machine,
        }
    })
}

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().unwrap_or_else(|e| {
        panic!(
            "{cmd:?} didn't run, is it installed? {}",
            ant_library::errors::chain(&e)
        )
    });
    assert!(
        out.status.success(),
        "{cmd:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// A project with an identity whose program reads its certificate only when told to: its
/// anthill.json's tls.reload, like ant-gateway's nginx. Each reload writes the certificate's last
/// line in PERSIST_DIR's `reloads.log`.
pub const RELOADING: &str = "e2e-reloading";
/// A program with a child, like ant-lumberjack's consul-template and Vector.
pub const SUPERVISING: &str = "e2e-supervising";

/// A version of a project, the agent or another, as `ah build` packages it.
pub struct Artifact {
    pub service: String,
    pub version: String,
    /// Each file beside the anthill.json, its mode and bytes.
    files: BTreeMap<String, (u32, Vec<u8>)>,
    manifest: Vec<u8>,
}

impl Artifact {
    /// The agent as it's built from this commit.
    pub fn good(version: &str) -> Self {
        // What the Makefile puts in the build's output directory.
        let mut files: BTreeMap<String, (u32, Vec<u8>)> = [
            SERVICE,
            "ant-host-agent-rollback",
            "ant-bouncer",
            "ant-identity",
        ]
        .into_iter()
        .map(|name| {
            let bytes = std::fs::read(build().out_dir.join(name)).unwrap();
            (name.to_string(), (0o755, bytes))
        })
        .collect();
        files.insert(
            "run.sh".to_string(),
            (
                0o755,
                std::fs::read(manifest_dir().join(".anthill/run.sh")).unwrap(),
            ),
        );
        Artifact {
            service: SERVICE.to_string(),
            version: version.to_string(),
            files,
            manifest: std::fs::read(manifest_dir().join("anthill.json")).unwrap(),
        }
    }

    /// RELOADING, a program that runs until it's stopped, and whose reload does nothing.
    pub fn reloading(version: &str) -> Self {
        let script = |body: &str| (0o755, format!("#!/bin/sh\n{body}\n").into_bytes());
        Artifact {
            service: RELOADING.to_string(),
            version: version.to_string(),
            files: BTreeMap::from([
                ("run.sh".to_string(), script("exec sleep infinity")),
                // Writes the last line of the certificate it was told to read again.
                (
                    "reload.sh".to_string(),
                    script(
                        r#"mkdir -p "$PERSIST_DIR"
tail -n 1 "$TYPESOFANTS_TLS_DIR/cert.pem" >>"$PERSIST_DIR/reloads.log""#,
                    ),
                ),
            ]),
            manifest: format!(
                r#"{{ "project": "{RELOADING}", "build": "makefile",
                     "tls": {{ "callers": [], "reload": "reload.sh" }} }}"#
            )
            .into_bytes(),
        }
    }

    /// SUPERVISING, a program with a child it stops itself when it's told to stop, like
    /// ant-lumberjack's consul-template and its Vector. The child writes in PERSIST_DIR's
    /// `stops.log` each SIGTERM it gets from anyone, and that its parent stopped it. The parent
    /// stops it with SIGWINCH, numbered after SIGTERM: sh runs pending traps in order, so a SIGTERM
    /// that reached the child too is written before the parent's signal ends it. Each idles on a
    /// process that never exits, not on a timer.
    pub fn supervising(version: &str) -> Self {
        let script = |body: &str| (0o755, format!("#!/bin/sh\n{body}\n").into_bytes());
        Artifact {
            service: SUPERVISING.to_string(),
            version: version.to_string(),
            files: BTreeMap::from([
                (
                    "run.sh".to_string(),
                    script(
                        r#"mkdir -p "$PERSIST_DIR"
./child.sh &
child=$!
trap 'kill -WINCH "$child"; wait "$child"; exit 0' TERM
wait "$child""#,
                    ),
                ),
                (
                    "child.sh".to_string(),
                    script(
                        r#"log="$PERSIST_DIR/stops.log"
trap 'echo "$VERSION got SIGTERM" >>"$log"' TERM
trap 'echo "$VERSION stopped by its parent" >>"$log"; kill "$idle"; exit 0' WINCH
echo "$VERSION ready" >>"$log"
while :; do
  tail -f /dev/null &
  idle=$!
  wait "$idle"
done"#,
                    ),
                ),
            ]),
            manifest: format!(r#"{{ "project": "{SUPERVISING}", "build": "makefile" }}"#)
                .into_bytes(),
        }
    }

    /// The agent built for another architecture, like the consul-template ant-lumberjack once
    /// shipped: a host's kernel refuses to run it with "Exec format error", and under Docker
    /// Desktop, which registers an x86_64 emulator, it crashes.
    pub fn foreign(version: &str) -> Self {
        let mut artifact = Artifact::good(version);
        for name in [SERVICE, "ant-host-agent-rollback"] {
            let (_, binary) = artifact.files.get_mut(name).unwrap();
            // e_machine, little-endian, at offset 18 of the ELF header.
            binary[18..20].copy_from_slice(&build().foreign_machine.to_le_bytes());
        }
        artifact
    }

    /// The .tar.gz ant-zookeeper sends a host, with the .env it renders for it.
    fn tarball(&self) -> Vec<u8> {
        let manifest: AnthillManifest = serde_json::from_slice(&self.manifest).unwrap();

        let mut env: BTreeMap<String, String> = manifest.to_port_env_vars().into_iter().collect();
        env.insert("TYPESOFANTS_ENV".into(), "prod".into());
        env.insert("VERSION".into(), self.version.clone());
        env.insert(
            "PERSIST_DIR".into(),
            format!("/home/ant/persist/{}", self.service),
        );
        env.insert(
            "ANT_HOST_AGENT_INSTALL_ROOT_DIR".into(),
            INSTALL_ROOT.into(),
        );
        // Nothing listens there: the agent registers nothing in Consul, which none of this needs.
        env.insert("ANT_MATCHMAKER_HTTP_PORT".into(), "3245".into());
        let env: String = env.iter().map(|(k, v)| format!("{k}=\"{v}\"\n")).collect();

        let mut tar = tar::Builder::new(GzEncoder::new(vec![], Compression::fast()));
        let mut add = |path: &str, mode: u32, bytes: &[u8]| {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(mode);
            header.set_cksum();
            tar.append_data(&mut header, path, bytes).unwrap();
        };
        for (name, (mode, bytes)) in &self.files {
            add(name, *mode, bytes);
        }
        add("anthill.json", 0o644, &self.manifest);
        add("VERSION", 0o644, self.version.as_bytes());
        add(".env", 0o644, env.as_bytes());
        tar.into_inner().unwrap().finish().unwrap()
    }
}

/// A host booted with systemd, running the agent `first` as its own unit, installed the way a new
/// host gets its first agent: a temporary agent outside the unit deploys it.
pub struct Host {
    container: ContainerAsync<GenericImage>,
    /// Every agent's, the temporary one's too, as user.e2e: agents serve only mutual TLS.
    mtls: reqwest::Client,
    _caller: TempDir,
}

impl Host {
    pub async fn new(first: &Artifact) -> Self {
        build();
        let container = GenericImage::new(IMAGE, "latest")
            .with_exposed_port(ContainerPort::Tcp(PORT))
            .with_exposed_port(ContainerPort::Tcp(BOOTSTRAP_PORT))
            .with_privileged(true)
            .with_cgroupns_mode(CgroupnsMode::Host)
            .with_mount(Mount::tmpfs_mount("/run"))
            .with_mount(Mount::tmpfs_mount("/run/lock"))
            .start()
            .await
            .expect("start the host's container");
        let ca = Ca::new("e2e root");
        let issued = ca.issue(&identity::machine_name(HOST));
        let caller = ca.issue(&identity::user_name(HOST));
        let host = Host {
            container,
            mtls: ant_library::tls::client(&Files::new(caller.path()), "127.0.0.1").unwrap(),
            _caller: caller,
        };
        host.sh("systemctl is-system-running --wait || true").await;

        for file in [CERTIFICATE_FILE, KEY_FILE, ROOTS_FILE] {
            host.copy(
                &format!("{ISSUED}/{file}"),
                std::fs::read(issued.path().join(file)).unwrap(),
            )
            .await;
        }
        let helper = format!("{INSTALL_ROOT}/{NOTARY_AGENT_SERVICE_ID}/current/spiffe-helper");
        host.copy(&helper, FAKE_SPIFFE_HELPER.as_bytes().to_vec())
            .await;
        host.sh(&format!("chmod 755 {helper}")).await;

        // The temporary agent runs from a copy of the first version, outside any unit of its own,
        // installed as docs/libre-notes.md installs a host's first: `current` names it, so the
        // identity unit it writes finds ant-identity there.
        let bootstrap = format!("{INSTALL_ROOT}/{SERVICE}/bootstrap");
        host.copy(&format!("{bootstrap}/artifact.tar.gz"), first.tarball())
            .await;
        host.sh(&format!(
            "ln -sfn {bootstrap} {INSTALL_ROOT}/{SERVICE}/current && \
             cd {bootstrap} && tar -xzf artifact.tar.gz && set -a && . ./.env && \
             systemd-run --unit=bootstrap --working-directory={bootstrap} \
               --setenv=PRIMARY_PORT={BOOTSTRAP_PORT} --setenv=METRICS_PORT=3298 \
               --setenv=PERSIST_DIR=$PERSIST_DIR \
               --setenv=ANT_HOST_AGENT_INSTALL_ROOT_DIR=$ANT_HOST_AGENT_INSTALL_ROOT_DIR \
               --setenv=ANT_MATCHMAKER_HTTP_PORT=$ANT_MATCHMAKER_HTTP_PORT \
               {bootstrap}/{SERVICE}"
        ))
        .await;
        host.wait_for_port(BOOTSTRAP_PORT).await;
        let status = host.deploy_through(BOOTSTRAP_PORT, first).await;
        assert!(status.is_success(), "bootstrap deploy failed: {status}");
        host.sh("systemctl stop bootstrap").await;

        host.wait_until("the first agent runs", |h| async move {
            h.running(SERVICE).await == Some(h.installation(SERVICE, &first.version))
        })
        .await;
        host
    }

    async fn copy(&self, path: &str, bytes: Vec<u8>) {
        let dir = Path::new(path).parent().unwrap().display().to_string();
        self.sh(&format!("mkdir -p {dir}")).await;
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(&bytes).unwrap();
        // The copy API takes a tar; docker cp does the same in one command.
        run(Command::new("docker").args([
            "cp",
            &file.path().to_string_lossy(),
            &format!("{}:{path}", self.container.id()),
        ]));
    }

    /// Runs a shell command on the host, its stdout.
    pub async fn sh(&self, cmd: &str) -> String {
        let mut result = self
            .container
            .exec(ExecCommand::new(["sh", "-c", cmd]))
            .await
            .unwrap_or_else(|e| panic!("exec {cmd}: {}", ant_library::errors::chain(&e)));
        let out = String::from_utf8(result.stdout_to_vec().await.unwrap()).unwrap();
        out.trim().to_string()
    }

    /// An agent's port, the agent's or the temporary one's, over mutual TLS by the host's name.
    async fn url(&self, port: u16, path: &str) -> String {
        let mapped = self.container.get_host_port_ipv4(port).await.unwrap();
        format!("https://{}:{mapped}{path}", identity::machine_name(HOST))
    }

    async fn wait_for_port(&self, port: u16) {
        let url = self.url(port, "/ping").await;
        self.wait_until("the agent answers", |h| {
            let url = url.clone();
            async move {
                h.mtls
                    .get(&url)
                    .send()
                    .await
                    .is_ok_and(|r| r.status().is_success())
            }
        })
        .await;
    }

    /// Returns once the file at `path` has the line `line`, as it's written, failing with the file
    /// and the journal if a minute goes by first.
    pub async fn until_line(&self, path: &str, line: &str) {
        let found = self
            .sh(&format!(
                "timeout 60 sh -c 'tail -n +1 -F {path} 2>/dev/null | grep -qxm1 \"{line}\"' && echo found"
            ))
            .await;
        if found != "found" {
            panic!(
                "never: {path} has {line:?}\n{}\n\n{}",
                self.sh(&format!("cat {path}")).await,
                self.sh("journalctl --no-pager -n 100").await
            );
        }
    }

    /// Polls until `check` holds, failing with the agent's journal after a minute.
    pub async fn wait_until<'a, F, Fut>(&'a self, what: &str, check: F)
    where
        F: Fn(&'a Host) -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(60) {
            if check(self).await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        panic!(
            "never: {what}\n{}\n\n{}",
            self.sh("systemctl --no-pager status 'ant-host-agent*' bootstrap")
                .await,
            self.sh("journalctl --no-pager -n 100").await
        );
    }

    /// Sends an artifact to the agent and enables it, as ant-zookeeper does: the enable's status.
    pub async fn deploy(&self, artifact: &Artifact) -> Result<StatusCode, reqwest::Error> {
        self.try_deploy_through(PORT, artifact).await
    }

    async fn deploy_through(&self, port: u16, artifact: &Artifact) -> StatusCode {
        self.try_deploy_through(port, artifact).await.unwrap()
    }

    async fn try_deploy_through(
        &self,
        port: u16,
        artifact: &Artifact,
    ) -> Result<StatusCode, reqwest::Error> {
        let form = reqwest::multipart::Form::new()
            .part("file", reqwest::multipart::Part::bytes(artifact.tarball()));
        self.mtls
            .post(self.url(port, "/service/service-registration").await)
            .header("X-Ant-Service-Id", &artifact.service)
            .header("X-Ant-Version", &artifact.version)
            .multipart(form)
            .send()
            .await?
            .error_for_status()?;
        self.mtls
            .post(self.url(port, "/service/service-installation").await)
            .json(&InstallServiceRequest {
                service_id: artifact.service.clone(),
                version: artifact.version.clone(),
            })
            .send()
            .await?
            .error_for_status()?;
        Ok(self
            .mtls
            .post(self.url(port, "/service/service").await)
            .json(&EnableServiceRequest {
                service_id: artifact.service.clone(),
                version: artifact.version.clone(),
            })
            .send()
            .await?
            .status())
    }

    /// Pings the agent over and over, one request after another, until `stop`: what a client sees
    /// of the agent meanwhile.
    pub async fn ping_continuously(&self) -> Pings {
        let url = self.url(PORT, "/ping").await;
        let client = self.mtls.clone();
        let (stop, mut stopped) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let mut failures = vec![];
            let mut sent = 0;
            while stopped.try_recv().is_err() {
                sent += 1;
                let res = client
                    .get(&url)
                    .send()
                    .await
                    .and_then(|r| r.error_for_status());
                if let Err(e) = res {
                    failures.push(format!("{e:?}"));
                }
            }
            (sent, failures)
        });
        Pings { stop, task }
    }

    /// The directory a service's version is installed in, its first install.
    pub fn installation(&self, service: &str, version: &str) -> String {
        format!("{INSTALL_ROOT}/{service}/{version}.1")
    }

    /// "active", "failed", ... as systemd reports a service's unit.
    pub async fn unit_state(&self, service: &str) -> String {
        self.sh(&format!("systemctl is-active {service}.service || true"))
            .await
    }

    /// The installation a service's `current` points to.
    pub async fn current(&self, service: &str) -> String {
        self.sh(&format!("readlink -f {INSTALL_ROOT}/{service}/current"))
            .await
    }

    /// The installation a service's unit's process runs, from its working directory: none while
    /// the unit isn't active.
    pub async fn running(&self, service: &str) -> Option<String> {
        if self.unit_state(service).await != "active" {
            return None;
        }
        let pid = self
            .sh(&format!(
                "systemctl show -p MainPID --value {service}.service"
            ))
            .await;
        match pid.as_str() {
            "" | "0" => None,
            pid => Some(self.sh(&format!("readlink /proc/{pid}/cwd")).await),
        }
    }

    /// The agent runs `version`, from `current`, and answers.
    pub async fn wait_for_agent(&self, version: &str) {
        self.wait_for(SERVICE, version).await;
        self.wait_for_port(PORT).await;
    }

    /// `service` runs `version`, from `current`.
    pub async fn wait_for(&self, service: &str, version: &str) {
        let installation = self.installation(service, version);
        self.wait_until(&format!("{service} runs {version}"), |h| {
            let installation = installation.clone();
            async move {
                h.running(service).await.as_deref() == Some(installation.as_str())
                    && h.current(service).await == installation
            }
        })
        .await;
    }
}

pub struct Pings {
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<(usize, Vec<String>)>,
}

impl Pings {
    /// How many pings went out, and each one's failure.
    pub async fn stop(self) -> (usize, Vec<String>) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap()
    }
}
