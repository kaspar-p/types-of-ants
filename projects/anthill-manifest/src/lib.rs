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
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub enum AnthillCluster {
    /// GlobalInfrastructure projects are projects that EACH host has and are connected to eachother, and have no preprod environments.
    /// User-facing projects SHOULD NOT communicate with these projects.
    /// All GlobalInfrastructure projects are registered with a global service store.
    #[serde(rename = "global_infrastructure")]
    GlobalInfrastructure,

    /// IsolatedEnvironment is the default.
    /// Services register with their environment as their role, and lookups only find their own role, meaning preproduction/beta services cannot find production services.
    #[serde(rename = "isolated_environment")]
    IsolatedEnvironment,
}

impl Default for AnthillCluster {
    fn default() -> Self {
        Self::IsolatedEnvironment
    }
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
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub enum AnthillBuildParallelism {
    #[serde(rename = "serial")]
    Serial,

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

impl Default for AnthillBuildParallelism {
    fn default() -> Self {
        Self::Parallel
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
    Postgres {
        /// Database name used to connect to the database.
        database_secret_name: String,

        /// Username used to connect to the database.
        username_secret_name: String,

        /// Password used to connect to the database.
        password_secret_name: String,

        /// The database ant-measuring-the-database connects to, whose tables its per-table
        /// metrics cover. The server-wide ones, like every database's size and the replication
        /// slots, are the same through any.
        monitoring_database: String,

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
    /// The database a postgres server is monitored through, none for any other archetype.
    pub fn monitoring_database(&self) -> Option<&str> {
        match self {
            AnthillArchetype::Postgres {
                monitoring_database,
                ..
            } => Some(monitoring_database),
            AnthillArchetype::Webservice => None,
        }
    }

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

    /// Returns port-derived environment variables for the given project name.
    /// Produces both short names (PORT, METRICS_PORT, CONFIG_PORT) and
    /// project-scoped names (ANT_FOO_PORT, ANT_FOO_METRICS_PORT, ANT_FOO_CONFIG_PORT).
    /// Served by `ant_library::serve`: it takes its ports from systemd's socket and reports ready.
    pub fn is_webservice(&self) -> bool {
        matches!(self.archetype, Some(AnthillArchetype::Webservice))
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

    /// The manifest with each port it declares taken from `env` instead, where `env` sets it
    /// under the name [`Self::to_port_env_vars`] gives it, like `ANT_DATA_FARM_PORT`. Dev's
    /// build.cfg runs projects on their own ports, apart from prod's.
    pub fn with_ports_from(mut self, project: &str, env: &HashMap<String, String>) -> Self {
        let upcase = project.to_uppercase().replace('-', "_");
        let port = |names: &[String]| -> Option<u16> {
            names
                .iter()
                .find_map(|name| env.get(name).and_then(|p| p.parse().ok()))
        };

        if let Some(ports) = self.ports.as_mut() {
            if ports.primary.is_some() {
                if let Some(p) = port(&[format!("{upcase}_PORT"), format!("{upcase}_PRIMARY_PORT")])
                {
                    ports.primary = Some(p);
                }
            }

            if let Some(p) = port(&[format!("{upcase}_METRICS_PORT")]) {
                ports.metrics = match ports.metrics.take() {
                    Some(Metrics::Port(_)) => Some(Metrics::Port(p)),
                    Some(Metrics::PortAndPath { path, .. }) => {
                        Some(Metrics::PortAndPath { port: p, path })
                    }
                    None => None,
                };
            }

            if ports.config.is_some() {
                if let Some(p) = port(&[format!("{upcase}_CONFIG_PORT")]) {
                    ports.config = Some(p);
                }
            }

            if ports.hand.is_some() {
                if let Some(p) = port(&[format!("{upcase}_HAND_PORT")]) {
                    ports.hand = Some(p);
                }
            }
        }

        self
    }

    pub fn to_port_env_vars(&self, project: &str) -> HashMap<String, String> {
        let mut vars = HashMap::new();
        let upcase = project.to_uppercase().replace('-', "_");

        let primary = self.ports.as_ref().and_then(|p| p.primary);
        if let Some(port) = primary {
            vars.insert("PORT".to_string(), port.to_string());
            vars.insert("PRIMARY_PORT".to_string(), port.to_string());
            vars.insert(format!("{upcase}_PORT"), port.to_string());
            vars.insert(format!("{upcase}_PRIMARY_PORT"), port.to_string());
        }

        let metrics = self
            .ports
            .as_ref()
            .and_then(|p| p.metrics.as_ref())
            .map(|m| m.port());
        if let Some(port) = metrics {
            vars.insert("METRICS_PORT".to_string(), port.to_string());
            vars.insert(format!("{upcase}_METRICS_PORT"), port.to_string());
        }

        if let Some(port) = self.ports.as_ref().and_then(|p| p.config) {
            vars.insert("CONFIG_PORT".to_string(), port.to_string());
            vars.insert(format!("{upcase}_CONFIG_PORT"), port.to_string());
        }

        if let Some(port) = self.ports.as_ref().and_then(|p| p.hand) {
            vars.insert("HAND_PORT".to_string(), port.to_string());
            vars.insert(format!("{upcase}_HAND_PORT"), port.to_string());
        }

        vars
    }

    pub fn validate(&self) -> Result<(), anyhow::Error> {
        // The services array, if contains other services like:
        //      service: "ant-lumberjack-config"
        // then must also contain:
        //      service: "ant-lumberjack"
        // to not cause confusion.
        if self.services.len() > 0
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
    use std::{collections::HashMap, path::PathBuf};

    use crate::{
        AnthillArchetype, AnthillManifest, AnthillSecret, AnthillSecretFormat, Route,
        RouteVisibility,
    };

    fn route(domain: &str) -> Route {
        serde_json::from_value(serde_json::json!({ "domain": domain, "visibility": "public" }))
            .unwrap()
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

    /// The database's Compose file publishes its hand's port from this variable.
    #[test]
    fn hand_port_is_a_port_variable() {
        let manifest: AnthillManifest = serde_json::from_value(serde_json::json!({
            "project": "ant-data-farm",
            "description": "the typesofants database",
            "build": "docker",
            "ports": { "primary": 7000, "hand": 3273 }
        }))
        .unwrap();

        let vars = manifest.to_port_env_vars("ant-data-farm");

        assert_eq!(vars.get("HAND_PORT").map(String::as_str), Some("3273"));
        assert_eq!(
            vars.get("ANT_DATA_FARM_HAND_PORT").map(String::as_str),
            Some("3273")
        );
    }

    fn data_farm() -> AnthillManifest {
        serde_json::from_value(serde_json::json!({
            "project": "ant-data-farm",
            "description": "the typesofants database",
            "build": "docker",
            "ports": { "primary": 7000, "hand": 3273, "metrics": 3274 }
        }))
        .unwrap()
    }

    /// Dev runs on its own ports, not prod's: prod's ant-data-farm port is 7000, which macOS's
    /// AirPlay Receiver listens on.
    #[test]
    fn dev_ports_replace_the_manifests() {
        let env = HashMap::from([
            ("ANT_DATA_FARM_PORT".to_string(), "3236".to_string()),
            ("ANT_DATA_FARM_METRICS_PORT".to_string(), "3284".to_string()),
        ]);

        let manifest = data_farm().with_ports_from("ant-data-farm", &env);
        let ports = manifest.ports.as_ref().unwrap();

        assert_eq!(ports.primary, Some(3236));
        assert_eq!(ports.metrics.as_ref().map(|m| m.port()), Some(3284));
        assert_eq!(ports.hand, Some(3273));

        let vars = manifest.to_port_env_vars("ant-data-farm");
        assert_eq!(vars.get("PRIMARY_PORT").map(String::as_str), Some("3236"));
        assert_eq!(
            vars.get("ANT_DATA_FARM_PORT").map(String::as_str),
            Some("3236")
        );
    }

    /// Only a port the project has: a dev variable doesn't give it a new one.
    #[test]
    fn dev_ports_add_no_ports() {
        let manifest: AnthillManifest = serde_json::from_value(serde_json::json!({
            "project": "ant-lumberjack",
            "description": "logs",
            "build": "docker",
            "ports": { "metrics": 3269 }
        }))
        .unwrap();
        let env = HashMap::from([(
            "ANT_LUMBERJACK_PRIMARY_PORT".to_string(),
            "3248".to_string(),
        )]);

        let manifest = manifest.with_ports_from("ant-lumberjack", &env);

        assert_eq!(manifest.ports.as_ref().unwrap().primary, None);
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
