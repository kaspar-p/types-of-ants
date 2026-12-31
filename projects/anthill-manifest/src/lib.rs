use std::{collections::HashMap, fs::File, io::Read, path::Path};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct AnthillManifest {
    pub project: String,
    pub description: Option<String>,

    pub build: AnthillBuild,

    #[serde(default)]
    pub build_parallelism: AnthillBuildParallelism,

    #[serde(default)]
    pub cluster: AnthillCluster,

    /// Project-type specific configuration.
    /// For example, databases have connection credentials (dbname + pw + user)
    pub archetype: Option<AnthillArchetype>,

    /// For the reverse-proxy to the outside, this setting affects the NGINX settings when
    /// this project deploys.
    #[serde(default)]
    pub routing: OneOrMany<Route>,

    /// What the project contributes to monitoring, applied during its own deploy without the
    /// monitoring projects being rebuilt or redeployed:
    /// ```json
    /// { "observability": { "log_metrics": "log-metrics.yaml" } }
    /// ```
    pub observability: Option<AnthillObservability>,

    /// Optionally deploy more than 1 systemd services alongside this one, with other entrypoints.
    /// All services get the same persist directory, working directory, secrets directory, and secrets.
    #[serde(default)]
    pub services: Vec<AnthillService>,

    /// A map of port-identifier to port number, for example:
    /// ```json
    /// { "primary": 3000 }
    /// ```
    /// where the port identifier will become a key in ant-matchmaker's Consul "meta" tag.
    ///
    /// Note that primary is the main port, but some projects that don't have main APIs
    /// may only have the config port, or only have a metrics port.
    pub ports: Option<Ports>,

    /// The project's identity, and who may call its primary port, which then serves mutual TLS
    /// only (docs/design/2026-12-13-mtls.md, Authorization):
    /// ```json
    /// { "tls": { "callers": ["service.ant-zookeeper", "user.*"] } }
    /// ```
    /// ant-host-agent keeps its certificate's files current, and registers a webservice with
    /// callers as `https`. A database's callers are its clients, each also logging in with its
    /// password. Without callers, the identity is only for the project's own calls, like a
    /// database client's, and it serves as it did.
    pub tls: Option<AnthillTls>,

    /// The secrets that will be exposed to this project at deploy-time, each with its format.
    /// The project can expect that {installation-dir}/secrets/{name}.secret will exist
    /// if configured as:
    /// ```json
    /// { "secrets": [{ "name": "name", "format": "text" }] }
    /// ```
    #[serde(default)]
    pub secrets: Vec<AnthillSecret>,

    /// The projects `ah dev` starts before this one, each in its own process, if they aren't
    /// running yet, by name:
    /// ```json
    /// { "dependencies": ["ant-matchmaker", "ant-data-farm"] }
    /// ```
    #[serde(default)]
    pub dependencies: Vec<String>,
}

/// Files in the project, by their path in it, that `anthill build` packs into the artifact.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct AnthillObservability {
    /// Vector transforms turning the project's logs into metrics, in ant-lumberjack on every host.
    /// A Vector config of `transforms:` reading from `labeled`, every log line labeled with its
    /// `app`, `host`, `level` and `role`. Transforms named `metrics_*` are served on
    /// ant-lumberjack's metrics port. Applied per environment, each reading its own logs.
    pub log_metrics: Option<String>,

    /// Prometheus alert rules (`groups:`), evaluated by ant-monitor. Applied in prod, over every
    /// environment's series: an alert's `role` label says which one it's about. Alerts are named
    /// `{project}.snake_case.nested`.
    pub alerts: Option<String>,

    /// Prometheus scrape jobs (`scrape_configs:`), scraped by ant-monitor, for targets the
    /// project's own metrics port doesn't cover, like an exporter's probes. Applied in prod, one
    /// Prometheus scraping every environment. Jobs are named `{project}` or `{project} <more>`, and
    /// find their targets in ant-monitor's Consul agent, written `server: "${CONSUL_ADDRESS}"`.
    /// They reach a target serving mutual TLS as ant-monitor, its identity's directory written
    /// `${TLS_DIR}`, asking for `service.{project}.${ROLE}`, the project's role.
    pub metrics_scrape_jobs: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnthillTls {
    /// Each a project, `service.<project>`, admitted in the project's own environment or as
    /// `infra`; each of a project's services, `service.<project>.*`; a person, `user.<name>`; or
    /// every person, `user.*`.
    pub callers: Vec<String>,

    /// A script in the artifact, beside run.sh, that has a program read its certificate's files
    /// again, for one that doesn't by itself, like nginx. ant-host-agent runs it as the unit's
    /// reload whenever the certificate or the roots change.
    #[serde(default)]
    pub reload: Option<String>,
}

impl AnthillTls {
    /// Whether its primary port serves mutual TLS: a project only calling others with its
    /// identity has no callers.
    pub fn serves(&self) -> bool {
        !self.callers.is_empty()
    }

    /// Whether `caller` is an entry that admits anyone. Naming an environment can't: one manifest
    /// serves prod and beta.
    fn is_caller(caller: &str) -> bool {
        if let Some(person) = caller.strip_prefix("user.") {
            return person == "*" || (!person.is_empty() && !person.contains('.'));
        }
        let project = caller.strip_suffix(".*").unwrap_or(caller);
        project
            .strip_prefix("service.")
            .is_some_and(|project| !project.is_empty() && !project.contains('.'))
    }
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub enum AnthillCluster {
    /// GlobalInfrastructure projects serve every environment, registered with the role `infra`,
    /// and have no environment of their own. Which hosts run one is services.json alone, and it
    /// deploys like every other project, a wave at a time with unwind.
    #[serde(rename = "global_infrastructure")]
    GlobalInfrastructure,

    /// IsolatedEnvironment is the default.
    /// Services register with their environment as their role, and lookups only find their own role, meaning preproduction/beta services cannot find production services.
    #[default]
    #[serde(rename = "isolated_environment")]
    IsolatedEnvironment,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnthillSecret {
    /// The secret's file name, without `.secret`.
    pub name: String,
    /// Each host gets a value of its own, in secrets-db's `hosts/<host>/`.
    #[serde(default)]
    pub host_specific: bool,
    /// What the value holds. `ah tool secret create` refuses a value that isn't this format, and
    /// ant-library's `secret::load` reads it as its type.
    pub format: AnthillSecretFormat,
}

/// What a secret holds. Each is a type in ant-library's `secret::format`, the only place it's
/// parsed or written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnthillSecretFormat {
    /// One value, like a password or a token.
    Text,
    /// Exactly 32 bytes, as they are, like an AES-256 key.
    #[serde(rename = "bytes_32")]
    Bytes32,
    /// `user:base64(sha256(password))[:namespace,...]` lines: who a server lets in.
    UserHash,
    /// `user:password`: how a client logs in.
    UserPassword,
    /// `host:user:password` lines: how a client logs in to each host.
    HostUserPassword,
    /// `alias:base64(32 bytes)` lines: keys by name.
    AliasKey,
    /// A PEM certificate chain.
    PemCertificate,
    /// A PEM private key.
    PemPrivateKey,
    /// A Consul agent's HCL config.
    ConsulConfig,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<T> Default for OneOrMany<T> {
    fn default() -> Self {
        Self::Many(vec![])
    }
}

// Convert to &[T] easily
impl<T> std::ops::Deref for OneOrMany<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match self {
            OneOrMany::One(item) => std::slice::from_ref(item),
            OneOrMany::Many(list) => list,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Route {
    /// If this project deploys a custom subdomain like "new-project.typesofants.org",
    /// then this should the full domain "new-project.typesofants.org".
    ///
    /// If the project just defines a subpath of "typesofants.org" it should still specify that
    /// alongside paths.
    pub domain: Option<String>,

    /// The query paths that get routed to this project. For example, ant-on-the-web wants
    /// all of the routes like /api/*, so would configure:
    /// ```json
    /// {
    ///   "paths": ["/api"]
    /// }
    /// ```
    ///
    /// If specified, domain must also be specified.
    #[serde(default)]
    pub paths: Vec<String>,

    /// Who may reach the route, required: "public" is the internet, "internal" only the LAN, for
    /// tools like Prometheus.
    pub visibility: RouteVisibility,

    /// Who keeps the domain's DNS records. "managed", the default, has the deploy point the domain
    /// at the gateway. "external" leaves its records alone, for typesofants.org, whose records
    /// ant-naming-domains and hand-made mail records keep.
    #[serde(default)]
    pub dns: RouteDns,

    /// Pages the gateway keeps and answers itself for visitors without `cookie`, so a burst of
    /// them costs one render every `seconds`. Only pages the same for every such visitor:
    /// ```json
    /// {
    ///   "cache": { "paths": ["/"], "cookie": "typesofants_auth", "seconds": 10 }
    /// }
    /// ```
    #[serde(default)]
    pub cache: Option<RouteCache>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RouteCache {
    /// Exact paths whose pages are kept, under the route's paths.
    pub paths: Vec<String>,
    /// The cookie a visitor's own page comes with, e.g. a login's: never kept nor answered from
    /// what's kept.
    pub cookie: String,
    /// How long a kept page is answered before the upstream renders it again.
    pub seconds: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RouteDns {
    #[default]
    Managed,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RouteVisibility {
    Public,
    Internal,
}

impl Route {
    /// The route's domain in `env`. `domain` is prod's, other environments add their name after
    /// the first label: ant-monitor.typesofants.org is ant-monitor.beta.typesofants.org in beta,
    /// and typesofants.org is beta.typesofants.org.
    pub fn domain_in(&self, env: &str) -> Option<String> {
        let domain = self.domain.as_deref()?;
        if env == "prod" {
            return Some(domain.to_string());
        }
        let labels: Vec<&str> = domain.split('.').collect();
        if labels.len() <= 2 {
            Some(format!("{env}.{domain}"))
        } else {
            Some(format!("{}.{env}.{}", labels[0], labels[1..].join(".")))
        }
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct AnthillService {
    /// The name of the service. If not specified
    pub service: String,

    /// The entrypoint script name. Must be located at .anthill/{entrypoint}
    /// For example, "run.sh" must be a file at ".anthill/run.sh"
    pub entrypoint: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Ports {
    /// This is the port that is returned on service-discovery requests as the default port.
    /// Most services that expose some networked interface should specify this:
    /// - Web services should specify their main API port.
    /// - Databases should specify their server connection port.
    pub primary: Option<u16>,

    /// The port that metrics are served from. This MAY be the same port as the primary,
    /// in the case of databases for example where the metric are collected via regular
    /// connection and querying of database-specific tables.
    ///
    /// But for web-services or public services it wouldn't be safe to serve metrics from
    /// the same port that serves end-user traffic.
    ///
    /// If this setting is not set, the ant-monitor prometheus will have nothing to monitor.
    ///
    /// If for some reason the project cannot natively export metrics (e.g. nginx), this
    /// port may be missing.
    pub metrics: Option<Metrics>,

    /// A separate port for admin/control-plane functionality to affect the service at runtime.
    /// Generally something that could be done via deployment.
    ///
    /// For example, the ant-lumberjack promtail project needs a dynamic set of log => metric
    /// rules to emit for ant-monitor. These dynamic rules are set at deploy-time OF OTHER SERVICES.
    /// There is a small server listening for those updates at this "config" port.
    ///
    /// The deployment system will use this port for deploy-time dynamic actions.
    pub config: Option<u16>,

    /// A database's hand: the container next to it, on its image, that dumps it. ant-backing-it-up
    /// finds it in Consul, as the database's `hand_port`.
    pub hand: Option<u16>,

    /// ant-bouncer, in front of a port whose program can't serve mutual TLS, like ebpf_exporter's
    /// (docs/design/2026-12-13-mtls.md, ant-bouncer).
    pub bouncer: Option<Bouncer>,
}

/// ant-bouncer's port, and the port it's in front of. The program listens on that one at
/// 127.0.0.1 only, and so on any other port declared with the same number; ant-bouncer serves
/// `port` as the project's identity and forwards to it, and Consul has `port` in its place.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Bouncer {
    pub port: u16,
    pub bounces: Bounced,
}

/// A port ant-bouncer can be in front of, by its key in `ports`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Bounced {
    #[serde(rename = "primary")]
    Primary,

    #[serde(rename = "metrics")]
    Metrics,
}

impl Ports {
    /// The port declared under `key`.
    pub fn port(&self, key: Bounced) -> Option<u16> {
        match key {
            Bounced::Primary => self.primary,
            Bounced::Metrics => self.metrics.as_ref().map(|m| m.port()),
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub enum AnthillBuildParallelism {
    #[serde(rename = "serial")]
    Serial,

    #[default]
    #[serde(rename = "parallel")]
    Parallel,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Metrics {
    Port(u16),
    PortAndPath { port: u16, path: String },
}

impl Metrics {
    pub fn port(&self) -> u16 {
        match self {
            Metrics::PortAndPath { port, .. } => *port,
            Metrics::Port(port) => *port,
        }
    }

    /// The declared path, None for the usual /metrics.
    pub fn path(&self) -> Option<&str> {
        match self {
            Metrics::PortAndPath { path, .. } => Some(path),
            Metrics::Port(_) => None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub enum AnthillBuild {
    #[serde(rename = "makefile")]
    Makefile,

    #[serde(rename = "docker")]
    Docker,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
pub enum AnthillArchetype {
    #[serde(rename = "postgres")]
    /// Named and owned as every database is, ant_library::db's DATABASE and OWNER.
    Postgres {
        /// The directory containing migration .sql and .sh files, which ant-zookeeper applies to
        /// the database after each environment's deployment.
        /// Defaults to "migrations"
        #[serde(default = "default_migration_dir")]
        migration_dir: String,
    },

    /// A typesofants service served by `ant_library::serve`. systemd holds its `ports` in a
    /// socket unit and hands them to each process it starts, so a restart refuses no connection,
    /// and counts it started once it reports ready (`Type=notify`).
    #[serde(rename = "webservice")]
    Webservice,
}

impl AnthillArchetype {
    /// The name as anthill.json spells it, e.g. for tagging services so tooling can find every
    /// postgres.
    pub fn name(&self) -> &'static str {
        match self {
            AnthillArchetype::Postgres { .. } => "postgres",
            AnthillArchetype::Webservice => "webservice",
        }
    }
}

fn default_migration_dir() -> String {
    "migrations".to_string()
}

// impl FromStr for AnthillArchetype {
//     type Err = String;

//     fn from_str(s: &str) -> Result<Self, Self::Err> {
//         match s.to_lowercase().as_str() {
//             "postgres" => Ok(AnthillArchetype::Postgres),
//             "webservice" => Ok(AnthillArchetype::Webservice),
//             s => Err(format!("No such archetype: {s}")),
//         }
//     }
// }

#[derive(thiserror::Error, Debug)]
pub enum AnthillManifestError {
    #[error("failed to read anthill manifest")]
    Io(#[from] std::io::Error),

    #[error("malformed anthill manifest")]
    Shape(#[from] serde_json::Error),

    #[error("malformed anthill manifest")]
    Malformed(#[from] anyhow::Error),
}

impl AnthillManifest {
    pub fn from_file(path: &Path) -> Result<Self, AnthillManifestError> {
        let mut manifest_buf = String::new();
        File::open(path)?.read_to_string(&mut manifest_buf)?;

        let manifest: AnthillManifest = serde_json::from_str(&manifest_buf)?;
        manifest.validate()?;

        Ok(manifest)
    }

    /// Served by `ant_library::serve`: it takes its ports from systemd's socket and reports ready.
    pub fn is_webservice(&self) -> bool {
        matches!(self.archetype, Some(AnthillArchetype::Webservice))
    }

    /// The port ant-bouncer forwards to, the program's on 127.0.0.1, for a project with a
    /// `bouncer` port.
    pub fn behind_bouncer(&self) -> Option<u16> {
        let ports = self.ports.as_ref()?;
        ports.port(ports.bouncer.as_ref()?.bounces)
    }

    /// ant-bouncer's port, when it's in front of `port`.
    pub fn bouncer_in_front_of(&self, port: u16) -> Option<u16> {
        match self.behind_bouncer() == Some(port) {
            true => self.ports.as_ref()?.bouncer.as_ref().map(|b| b.port),
            false => None,
        }
    }

    /// Where callers reach the project's primary port, and whether over mutual TLS: ant-bouncer's
    /// port in front of it, or the port as the project serves it. None without one.
    pub fn primary_endpoint(&self) -> Option<(u16, bool)> {
        let primary = self.ports.as_ref()?.primary?;
        Some(match self.bouncer_in_front_of(primary) {
            Some(bouncer) => (bouncer, true),
            None => (primary, self.tls.as_ref().is_some_and(|tls| tls.serves())),
        })
    }

    /// Every port the project listens on, each once: what its socket unit holds.
    pub fn listen_ports(&self) -> Vec<u16> {
        let mut ports: Vec<u16> = self
            .ports
            .iter()
            .flat_map(|p| [p.primary, p.metrics.as_ref().map(|m| m.port()), p.config])
            .flatten()
            .collect();
        ports.sort();
        ports.dedup();
        ports
    }

    /// Each port the project declares, as a variable named after its key: PRIMARY_PORT,
    /// METRICS_PORT, CONFIG_PORT and HAND_PORT. The primary port is PORT too, the name Node's
    /// servers and the images run outside the fleet, like ant-archive-storage's, listen on.
    pub fn to_port_env_vars(&self) -> HashMap<String, String> {
        let Some(ports) = self.ports.as_ref() else {
            return HashMap::new();
        };
        [
            ("PRIMARY_PORT", ports.primary),
            ("PORT", ports.primary),
            ("METRICS_PORT", ports.metrics.as_ref().map(|m| m.port())),
            ("CONFIG_PORT", ports.config),
            ("HAND_PORT", ports.hand),
        ]
        .into_iter()
        .filter_map(|(name, port)| Some((name.to_string(), port?.to_string())))
        .collect()
    }

    pub fn validate(&self) -> Result<(), anyhow::Error> {
        // The services array, if contains other services like:
        //      service: "ant-lumberjack-config"
        // then must also contain:
        //      service: "ant-lumberjack"
        // to not cause confusion.
        if !self.services.is_empty()
            && self
                .services
                .iter()
                .find(|s| s.service == self.project)
                .is_none()
        {
            return Err(anyhow::Error::msg(format!(
                "The .services entry is nonempty but does not contain entry with 'service={}'",
                self.project
            )));
        }

        if let Some(tls) = &self.tls {
            for caller in &tls.callers {
                anyhow::ensure!(
                    AnthillTls::is_caller(caller),
                    "{}'s tls.callers names {caller:?}, which is no service.<project>, \
                     service.<project>.*, user.<name> or user.*",
                    self.project
                );
            }
            if let Some(reload) = &tls.reload {
                anyhow::ensure!(
                    !reload.is_empty()
                        && !reload.starts_with('.')
                        && reload
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)),
                    "{}'s tls.reload is {reload:?}, not a script's name in its artifact",
                    self.project
                );
            }
            anyhow::ensure!(
                !tls.serves() || self.ports.as_ref().and_then(|p| p.primary).is_some(),
                "{} has tls callers without ports.primary, the port it serves mutual TLS on",
                self.project
            );
        }

        if let Some(ports) = self.ports.as_ref()
            && let Some(bouncer) = ports.bouncer.as_ref()
        {
            anyhow::ensure!(
                self.tls.is_some(),
                "{} has ports.bouncer without tls: ant-bouncer serves as the project's identity",
                self.project
            );
            anyhow::ensure!(
                ports.port(bouncer.bounces).is_some(),
                "{}'s ports.bouncer bounces {:?}, a port it doesn't declare",
                self.project,
                bouncer.bounces
            );
            anyhow::ensure!(
                !self.listen_ports().contains(&bouncer.port) && ports.hand != Some(bouncer.port),
                "{}'s ports.bouncer.port {} is another of its ports too",
                self.project,
                bouncer.port
            );
            anyhow::ensure!(
                !self.is_webservice(),
                "{} is a webservice with ports.bouncer: it serves mutual TLS itself",
                self.project
            );
        }

        if matches!(self.archetype, Some(AnthillArchetype::Postgres { .. })) {
            // Its clients log in by their certificates, and its hand serves mutual TLS as it.
            anyhow::ensure!(
                self.tls.as_ref().is_some_and(AnthillTls::serves),
                "{} is a postgres database without tls callers",
                self.project
            );

            // Every database has a hand, which ant-backing-it-up dumps it through: it listens on
            // the hand port, its metrics on the metrics port.
            let ports = self.ports.as_ref();
            anyhow::ensure!(
                ports.and_then(|p| p.hand).is_some(),
                "{} is a postgres database without ports.hand, where its hand listens",
                self.project
            );
            anyhow::ensure!(
                ports.and_then(|p| p.metrics.as_ref()).is_some(),
                "{} is a postgres database without ports.metrics, its hand's metrics",
                self.project
            );
        }

        // If .routing.paths, then also .routing.domain must be set
        for route in self.routing.iter() {
            if !route.paths.is_empty() && route.domain.is_none() {
                return Err(anyhow::Error::msg(
                    "You must specify .paths alongside .domain within .routing, or else we don't \
                     know which domain to modify!",
                ));
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod test {
    use std::path::PathBuf;

    use crate::{
        AnthillArchetype, AnthillManifest, AnthillSecret, AnthillSecretFormat, Route,
        RouteVisibility,
    };

    fn route(domain: &str) -> Route {
        serde_json::from_value(serde_json::json!({ "domain": domain, "visibility": "public" }))
            .unwrap()
    }

    fn with_tls(tls: serde_json::Value, ports: serde_json::Value) -> AnthillManifest {
        serde_json::from_value(serde_json::json!({
            "project": "ant-host-agent",
            "build": "makefile",
            "ports": ports,
            "tls": tls,
        }))
        .unwrap()
    }

    /// ebpf_exporter's metrics, behind ant-bouncer: the program listens on the metrics port.
    #[test]
    fn bouncer_in_front_of_the_metrics_port_is_valid() {
        let manifest = with_tls(
            serde_json::json!({ "callers": [] }),
            serde_json::json!({ "metrics": 3278, "bouncer": { "port": 3290, "bounces": "metrics" } }),
        );

        manifest.validate().unwrap();
        assert_eq!(manifest.behind_bouncer(), Some(3278));
    }

    /// Grafana's one port, its pages and its metrics, behind ant-bouncer.
    #[test]
    fn bouncer_in_front_of_one_port_both_primary_and_metrics_is_valid() {
        let manifest = with_tls(
            serde_json::json!({ "callers": ["service.ant-gateway"] }),
            serde_json::json!({ "primary": 3243, "metrics": 3243, "bouncer": { "port": 3292, "bounces": "primary" } }),
        );

        manifest.validate().unwrap();
        assert_eq!(manifest.behind_bouncer(), Some(3243));
        assert_eq!(manifest.bouncer_in_front_of(3243), Some(3292));
    }

    /// spire-server's metrics, behind ant-bouncer, beside its API, which serves SPIRE's own TLS.
    #[test]
    fn bouncer_in_front_of_the_metrics_port_beside_a_primary_port_is_valid() {
        let manifest = with_tls(
            serde_json::json!({ "callers": [] }),
            serde_json::json!({ "primary": 3285, "metrics": 3286, "bouncer": { "port": 3293, "bounces": "metrics" } }),
        );

        manifest.validate().unwrap();
        assert_eq!(manifest.behind_bouncer(), Some(3286));
        assert_eq!(manifest.bouncer_in_front_of(3286), Some(3293));
        assert_eq!(manifest.primary_endpoint(), Some((3285, false)));
    }

    #[test]
    fn primary_endpoint_is_the_primary_port_as_it_serves_it() {
        let plain: AnthillManifest = serde_json::from_value(serde_json::json!({
            "project": "ant-on-the-web",
            "build": "makefile",
            "ports": { "primary": 3231 },
        }))
        .unwrap();
        let tls = with_tls(
            serde_json::json!({ "callers": ["user.*"] }),
            serde_json::json!({ "primary": 3245 }),
        );
        let none = with_tls(
            serde_json::json!({ "callers": [] }),
            serde_json::json!({ "metrics": 3266 }),
        );

        assert_eq!(plain.primary_endpoint(), Some((3231, false)));
        assert_eq!(tls.primary_endpoint(), Some((3245, true)));
        assert_eq!(none.primary_endpoint(), None);
    }

    /// Callers reach ant-bouncer, over mutual TLS, never the program behind it.
    #[test]
    fn primary_endpoint_is_the_bouncer_in_front_of_the_primary_port() {
        let manifest = with_tls(
            serde_json::json!({ "callers": ["service.ant-gateway"] }),
            serde_json::json!({ "primary": 3243, "metrics": 3243, "bouncer": { "port": 3292, "bounces": "primary" } }),
        );

        assert_eq!(manifest.primary_endpoint(), Some((3292, true)));
    }

    /// ant-bouncer forwards to a port the project declares; without it, there's nothing to forward to.
    #[test]
    fn bouncer_bouncing_an_undeclared_port_is_invalid() {
        let manifest = with_tls(
            serde_json::json!({ "callers": [] }),
            serde_json::json!({ "metrics": 3278, "bouncer": { "port": 3290, "bounces": "primary" } }),
        );

        assert!(manifest.validate().is_err());
    }

    /// ant-bouncer and the program can't both listen on one port.
    #[test]
    fn bouncer_on_another_declared_port_is_invalid() {
        let manifest = with_tls(
            serde_json::json!({ "callers": [] }),
            serde_json::json!({ "primary": 3285, "metrics": 3286, "bouncer": { "port": 3285, "bounces": "metrics" } }),
        );

        assert!(manifest.validate().is_err());
    }

    /// ant-bouncer serves as the project's identity, which a project without `tls` has none of.
    #[test]
    fn bouncer_without_tls_is_invalid() {
        let manifest: AnthillManifest = serde_json::from_value(serde_json::json!({
            "project": "ant-worker-ebpf-exporter",
            "build": "makefile",
            "ports": { "metrics": 3278, "bouncer": { "port": 3290, "bounces": "metrics" } },
        }))
        .unwrap();

        assert!(manifest.validate().is_err());
    }

    #[test]
    fn tls_project_naming_projects_and_people_is_valid() {
        let manifest = with_tls(
            serde_json::json!({ "callers": ["service.ant-zookeeper", "service.ant-archive.*", "user.*"] }),
            serde_json::json!({ "primary": 3232 }),
        );

        manifest.validate().unwrap();
    }

    /// An entry names a project, in the caller's own environment: naming the environment, or
    /// something not a project or person, can't admit anyone.
    #[test]
    fn tls_caller_naming_an_environment_or_no_project_is_invalid() {
        for caller in [
            "service.ant-zookeeper.infra",
            "service.",
            "machine.antworker004",
            "user.",
            "user.kaspar.prod",
            "*",
        ] {
            let manifest = with_tls(
                serde_json::json!({ "callers": [caller] }),
                serde_json::json!({ "primary": 3232 }),
            );

            assert!(manifest.validate().is_err(), "{caller} was accepted");
        }
    }

    /// A person is the same person in every environment, so their name is a whole entry.
    #[test]
    fn tls_caller_naming_a_person_is_valid() {
        let manifest = with_tls(
            serde_json::json!({ "callers": ["user.kasparpoland"] }),
            serde_json::json!({ "primary": 3232 }),
        );

        assert!(manifest.validate().is_ok());
    }

    /// The callers are who may call the primary port, which serves mutual TLS.
    #[test]
    fn tls_project_without_a_primary_port_is_invalid() {
        let manifest = with_tls(
            serde_json::json!({ "callers": ["user.*"] }),
            serde_json::json!({ "metrics": 3233 }),
        );

        assert!(manifest.validate().is_err());
    }

    /// A project calling others with its identity, like a database's client, serves nothing over
    /// it, so it needs no primary port for it.
    #[test]
    fn tls_project_without_callers_serves_no_mutual_tls() {
        let manifest = with_tls(
            serde_json::json!({ "callers": [] }),
            serde_json::json!({ "metrics": 3233 }),
        );

        assert!(manifest.validate().is_ok());
        assert!(!manifest.tls.unwrap().serves());
    }

    #[test]
    fn tls_project_with_callers_serves_mutual_tls() {
        let manifest = with_tls(
            serde_json::json!({ "callers": ["user.*"] }),
            serde_json::json!({ "primary": 3232 }),
        );

        assert!(manifest.tls.unwrap().serves());
    }

    /// Every secret says what's in it, so `ah tool secret create` can refuse a malformed one.
    #[test]
    fn secret_without_format_is_invalid() {
        let secret: Result<AnthillSecret, _> =
            serde_json::from_value(serde_json::json!({ "name": "jwt" }));

        assert!(secret.is_err());
    }

    #[test]
    fn secret_as_a_bare_name_is_invalid() {
        let secret: Result<AnthillSecret, _> = serde_json::from_value(serde_json::json!("jwt"));

        assert!(secret.is_err());
    }

    #[test]
    fn secret_format_is_read() {
        let secret: AnthillSecret = serde_json::from_value(serde_json::json!({
            "name": "ant_archive_storage_auth",
            "host_specific": true,
            "format": "user_hash"
        }))
        .unwrap();

        assert_eq!(secret.name, "ant_archive_storage_auth");
        assert!(secret.host_specific);
        assert_eq!(secret.format, AnthillSecretFormat::UserHash);
    }

    #[test]
    fn secret_is_not_host_specific_unless_it_says_so() {
        let secret: AnthillSecret =
            serde_json::from_value(serde_json::json!({ "name": "jwt", "format": "text" })).unwrap();

        assert!(!secret.host_specific);
    }

    /// Whether a route is on the internet has to be a decision, never a default.
    #[test]
    fn route_without_visibility_is_invalid() {
        let route: Result<Route, _> =
            serde_json::from_value(serde_json::json!({ "domain": "ant-monitor.typesofants.org" }));

        assert!(route.is_err());
    }

    #[test]
    fn route_visibility_is_read() {
        let route: Route = serde_json::from_value(serde_json::json!({
            "domain": "ant-monitor.typesofants.org",
            "visibility": "internal"
        }))
        .unwrap();

        assert_eq!(route.visibility, RouteVisibility::Internal);
    }

    #[test]
    fn route_cache_is_read() {
        let route: Route = serde_json::from_value(serde_json::json!({
            "domain": "typesofants.org",
            "visibility": "public",
            "cache": { "paths": ["/"], "cookie": "typesofants_auth", "seconds": 10 }
        }))
        .unwrap();

        let cache = route.cache.unwrap();
        assert_eq!(cache.paths, vec!["/".to_string()]);
        assert_eq!(cache.cookie, "typesofants_auth");
        assert_eq!(cache.seconds, 10);
    }

    #[test]
    fn route_domain_in_prod_is_the_manifests() {
        assert_eq!(
            route("ant-monitor.typesofants.org")
                .domain_in("prod")
                .as_deref(),
            Some("ant-monitor.typesofants.org")
        );
    }

    /// {project}.typesofants.org in beta is {project}.beta.typesofants.org.
    #[test]
    fn route_domain_in_another_environment_gains_its_name() {
        assert_eq!(
            route("ant-monitor.typesofants.org")
                .domain_in("beta")
                .as_deref(),
            Some("ant-monitor.beta.typesofants.org")
        );
        assert_eq!(
            route("typesofants.org").domain_in("beta").as_deref(),
            Some("beta.typesofants.org")
        );
    }

    fn data_farm() -> AnthillManifest {
        serde_json::from_value(serde_json::json!({
            "project": "ant-data-farm",
            "description": "the typesofants database",
            "build": "docker",
            "ports": { "primary": 3236, "hand": 3273, "metrics": 3274 }
        }))
        .unwrap()
    }

    /// Each port has one name, its anthill.json key's: every project reads its own the same way.
    #[test]
    fn port_variables_are_named_after_the_manifests_keys() {
        let vars = data_farm().to_port_env_vars();

        let mut names: Vec<&str> = vars.keys().map(String::as_str).collect();
        names.sort();
        assert_eq!(
            names,
            vec!["HAND_PORT", "METRICS_PORT", "PORT", "PRIMARY_PORT"]
        );
        assert_eq!(vars["PRIMARY_PORT"], "3236");
        assert_eq!(vars["PORT"], "3236");
    }

    fn database(tls: serde_json::Value) -> AnthillManifest {
        database_with_ports(
            tls,
            serde_json::json!({ "primary": 3236, "hand": 3273, "metrics": 3274 }),
        )
    }

    fn database_with_ports(tls: serde_json::Value, ports: serde_json::Value) -> AnthillManifest {
        let mut manifest = serde_json::json!({
            "project": "ant-data-farm",
            "build": "docker",
            "archetype": { "postgres": {} },
            "ports": ports,
        });
        if !tls.is_null() {
            manifest["tls"] = tls;
        }
        serde_json::from_value(manifest).unwrap()
    }

    /// A database's callers, which log in by their certificates.
    fn callers() -> serde_json::Value {
        serde_json::json!({ "callers": ["service.ant-zookeeper"] })
    }

    /// A database needs no secret: its name and owner are every database's, nothing logs in to it
    /// with a password, and its hand admits callers by their certificates.
    #[test]
    fn postgres_project_with_tls_is_valid() {
        database(callers()).validate().unwrap();
    }

    /// Its hand serves mutual TLS as the database's identity, and its clients log in by theirs.
    #[test]
    fn postgres_project_without_tls_is_invalid() {
        let manifest = database(serde_json::Value::Null);

        let err = manifest.validate().unwrap_err();

        assert!(format!("{err:#}").contains("tls"), "{err:#}");
    }

    /// Every database has a hand, at its hand port, its metrics at the metrics port.
    #[test]
    fn postgres_project_without_a_hand_port_is_invalid() {
        let manifest = database_with_ports(
            callers(),
            serde_json::json!({ "primary": 3236, "metrics": 3274 }),
        );

        let err = manifest.validate().unwrap_err();

        assert!(format!("{err:#}").contains("hand"), "{err:#}");
    }

    #[test]
    fn postgres_project_without_a_metrics_port_is_invalid() {
        let manifest = database_with_ports(
            callers(),
            serde_json::json!({ "primary": 3236, "hand": 3273 }),
        );

        let err = manifest.validate().unwrap_err();

        assert!(format!("{err:#}").contains("metrics"), "{err:#}");
    }

    /// Every database's Compose project runs its hand beside it, on its image.
    #[test]
    fn postgres_projects_declare_their_hand() {
        let projects_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");

        let mut checked = 0;
        for entry in std::fs::read_dir(&projects_dir).unwrap() {
            let project_dir = entry.unwrap().path();
            let manifest_path = project_dir.join("anthill.json");
            if !manifest_path.exists() {
                continue;
            }
            let manifest = AnthillManifest::from_file(&manifest_path).unwrap();
            if !matches!(manifest.archetype, Some(AnthillArchetype::Postgres { .. })) {
                continue;
            }

            let compose =
                std::fs::read_to_string(project_dir.join("docker-compose.yml")).unwrap_or_default();
            let hand = compose
                .split(&format!("\n  {}-hand:\n", manifest.project))
                .nth(1)
                .unwrap_or_else(|| panic!("{} declares no {0}-hand", manifest.project));
            let hand = hand.split("\n\n").next().unwrap();
            assert!(
                hand.contains(r#"entrypoint: ["ant-db-hand"]"#),
                "{}-hand isn't ant-db-hand",
                manifest.project
            );
            checked += 1;
        }

        assert!(checked > 0, "no postgres projects found");
    }

    #[test]
    fn postgres_projects_have_their_migration_dir() {
        let projects_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");

        let mut checked = 0;
        for entry in std::fs::read_dir(&projects_dir).unwrap() {
            let project_dir = entry.unwrap().path();
            let manifest_path = project_dir.join("anthill.json");
            if !manifest_path.exists() {
                continue;
            }

            let manifest = AnthillManifest::from_file(&manifest_path).unwrap();
            if let Some(AnthillArchetype::Postgres { migration_dir, .. }) = manifest.archetype {
                assert!(
                    project_dir.join(&migration_dir).is_dir(),
                    "{} has no migration dir {migration_dir}",
                    project_dir.display()
                );
                checked += 1;
            }
        }

        assert!(checked > 0, "no postgres projects found");
    }
}
