use std::path::Path;

use ant_library::services::Services;
use anthill_manifest::AnthillManifest;
use anyhow::Context;
use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use super::zookeeper_root;
use crate::git::GitState;

/// The typesofants tailnet, through ant-switchboard's (headscale's) REST API at its public
/// address, so it works from anywhere: its nodes, and the keys hosts and laptops join with.
#[derive(clap::Args)]
pub struct TailnetCmd {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Every node: its name, tailnet address, user or tags, when it was last online, and its
    /// approved routes.
    List,
    /// Makes a single-use pre-auth key, valid a day, for what joins as `name`, written as the
    /// secret ant-tunneler logs in with. A host in services.json gets it in prod's secrets,
    /// tagged for how ant-tunneler runs there, and joins on ant-tunneler's next deploy. A user the
    /// policy names, made if missing, gets it in secrets/dev, and `ah dev ant-tunneler` joins this
    /// laptop with it.
    Join { name: String },
    /// Removes a node by name, like a host that's gone. It joins again only with a new key.
    Remove { node: String },
    /// Replaces the API key: makes a new one, writes it as the secret, and only then expires
    /// every other key. Without a working key, ant-switchboard's api-key.sh makes one on its
    /// host.
    RotateApiKey,
}

/// Every node is tagged a host, the one advertising the LAN a router too, as the policy names
/// them.
const HOST_TAG: &str = "tag:host";
const ROUTER_TAG: &str = "tag:router";

/// ant-tunneler's run.sh advertises these routes, set in services.json's additional_vars.
const ADVERTISE_ROUTES_VAR: &str = "ANT_TUNNELER_ADVERTISE_ROUTES";

/// A key is used once, at a node's first login; after that its state logs it in. A day is long
/// enough to deploy with.
const KEY_LIFETIME: TimeDelta = TimeDelta::days(1);

/// The API key is replaced when it may have leaked, never because it ran out.
const API_KEY_LIFETIME: TimeDelta = TimeDelta::days(365 * 100);

pub async fn tailnet(cmd: TailnetCmd) -> Result<(), anyhow::Error> {
    let projects = GitState::new()
        .context("failed to find git root")?
        .root
        .join("projects");
    let headscale = Headscale::prod()?;

    match cmd.action {
        Action::List => {
            for line in render_nodes(&headscale.nodes().await?) {
                println!("{line}");
            }
        }
        Action::Join { name } => {
            let services = Services::from_path(&projects.join("../services.json"))
                .context("reading services.json")?;
            let users = policy_users(&read_json(&projects.join("ant-switchboard/policy.json"))?);
            match joining(&services, &users, &name)? {
                Joining::Host { tags } => join_host(&headscale, &projects, &name, &tags).await?,
                Joining::Laptop => join_laptop(&headscale, &projects, &name).await?,
            }
        }
        Action::Remove { node } => {
            headscale.remove(&node).await?;
            println!("Removed {node}");
        }
        Action::RotateApiKey => {
            let path = api_key_path()?;
            headscale
                .rotate_api_key(|key| {
                    std::fs::write(&path, key)
                        .with_context(|| format!("writing {}", path.display()))
                })
                .await?;
            println!(
                "Wrote the new API key to {}; every other key is expired.",
                path.display()
            );
        }
    }
    Ok(())
}

/// Writes `host`'s key, tagged `tags`, as its secret, for ant-tunneler's next deploy there.
async fn join_host(
    headscale: &Headscale,
    projects: &Path,
    host: &str,
    tags: &[String],
) -> Result<(), anyhow::Error> {
    let key = headscale.preauth_key(None, tags).await?;
    let path = ant_zookeeper::fs::host_specific_secret_file_path(
        &zookeeper_root()?,
        "prod",
        &tunneler_secret(projects)?,
        host,
    );
    std::fs::create_dir_all(path.parent().context("a secret's directory")?)?;
    std::fs::write(&path, key_string(&key)?)
        .with_context(|| format!("writing {}", path.display()))?;
    println!(
        "Wrote {host}'s key, tagged {}, to {}. It expires {}: ant-tunneler's next deploy \
         there joins with it.",
        tags.join(","),
        path.display(),
        key["expiration"].as_str().unwrap_or_default()
    );
    Ok(())
}

/// Writes a key for a laptop of `user`, made if missing, as the dev secret ant-tunneler's dev.sh
/// logs the laptop in with, the way run.sh logs a host in with its own.
async fn join_laptop(
    headscale: &Headscale,
    projects: &Path,
    user: &str,
) -> Result<(), anyhow::Error> {
    let user_id = headscale.user_id(user).await?;
    let key = headscale.preauth_key(Some(&user_id), &[]).await?;
    let path = projects
        .join("../secrets/dev")
        .join(ant_zookeeper::fs::secret_file_name(&tunneler_secret(
            projects,
        )?));
    std::fs::write(&path, key_string(&key)?)
        .with_context(|| format!("writing {}", path.display()))?;
    println!(
        "Wrote {user}'s key to {}. It expires {}: `ah dev ant-tunneler` joins this laptop with it.",
        path.display(),
        key["expiration"].as_str().unwrap_or_default()
    );
    Ok(())
}

/// The secret ant-tunneler logs in with, as its anthill.json names it.
fn tunneler_secret(projects: &Path) -> Result<String, anyhow::Error> {
    Ok(
        AnthillManifest::from_file(&projects.join("ant-tunneler/anthill.json"))
            .context("reading ant-tunneler's anthill.json")?
            .secrets
            .into_iter()
            .find(|s| s.is_host_specific())
            .context("ant-tunneler's anthill.json names no host-specific secret")?
            .name()
            .to_string(),
    )
}

/// Where this tool keeps ant-switchboard's API key, with prod's secrets.
fn api_key_path() -> Result<std::path::PathBuf, anyhow::Error> {
    Ok(ant_zookeeper::fs::secret_file_path(
        &zookeeper_root()?,
        "prod",
        "ant_switchboard_api_key",
    ))
}

fn read_json(file: &Path) -> Result<Value, anyhow::Error> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    serde_json::from_str(&text).with_context(|| format!("{} isn't JSON", file.display()))
}

fn key_string(key: &Value) -> Result<&str, anyhow::Error> {
    key["key"]
        .as_str()
        .with_context(|| format!("headscale made a key with no key: {key}"))
}

/// What joins as `name`: a host services.json runs ant-tunneler on, or a laptop of a user the
/// policy names.
#[derive(Debug, PartialEq)]
enum Joining {
    /// A host, whose key carries these tags.
    Host {
        tags: Vec<String>,
    },
    Laptop,
}

fn joining(services: &Services, users: &[String], name: &str) -> Result<Joining, anyhow::Error> {
    let host = services.hosts.contains_key(name);
    let user = users.iter().any(|u| u == name);
    match (host, user) {
        (true, true) => anyhow::bail!(
            "{name} is both a host in services.json and a user in ant-switchboard's policy, \
             rename one"
        ),
        (true, false) => Ok(Joining::Host {
            tags: host_tags(services, name)?,
        }),
        (false, true) => Ok(Joining::Laptop),
        (false, false) => {
            let mut hosts: Vec<&str> = services.hosts.keys().map(String::as_str).collect();
            hosts.sort();
            anyhow::bail!(
                "{name} is neither a host in services.json nor a user in ant-switchboard's \
                 policy. Hosts: {}. Users: {}",
                hosts.join(", "),
                users.join(", ")
            )
        }
    }
}

/// The tags `host`'s key carries: a host, and a router if its ant-tunneler advertises routes.
fn host_tags(services: &Services, host: &str) -> Result<Vec<String>, anyhow::Error> {
    let tunneler = services
        .hosts
        .get(host)
        .with_context(|| format!("services.json has no host {host}"))?
        .services
        .iter()
        .find(|s| s.project == "ant-tunneler")
        .with_context(|| format!("services.json runs no ant-tunneler on {host}"))?;
    let routes = tunneler
        .additional_vars
        .as_ref()
        .and_then(|vars| vars.get(ADVERTISE_ROUTES_VAR))
        .is_some_and(|routes| !routes.is_empty());

    let mut tags = vec![HOST_TAG.to_string()];
    if routes {
        tags.push(ROUTER_TAG.to_string());
    }
    Ok(tags)
}

/// The users `policy` names, like kasparlaptop in "kasparlaptop@" and "kasparlaptop@:13991".
fn policy_users(policy: &Value) -> Vec<String> {
    fn walk(value: &Value, users: &mut Vec<String>) {
        match value {
            Value::String(s) => {
                if let Some((user, _)) = s.split_once('@') {
                    let named = !user.is_empty()
                        && user
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
                    if named && !users.iter().any(|u| u == user) {
                        users.push(user.to_string());
                    }
                }
            }
            Value::Array(values) => values.iter().for_each(|v| walk(v, users)),
            Value::Object(map) => map.values().for_each(|v| walk(v, users)),
            _ => {}
        }
    }
    let mut users = vec![];
    walk(policy, &mut users);
    users
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    id: String,
    given_name: String,
    #[serde(default)]
    ip_addresses: Vec<String>,
    user: Option<User>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    online: bool,
    last_seen: Option<DateTime<Utc>>,
    #[serde(default)]
    approved_routes: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct User {
    id: String,
    name: String,
}

/// One line per node, by name: its name, addresses, tags or user, online or last seen, and
/// approved routes.
fn render_nodes(nodes: &[Node]) -> Vec<String> {
    let mut nodes: Vec<&Node> = nodes.iter().collect();
    nodes.sort_by(|a, b| a.given_name.cmp(&b.given_name));
    nodes
        .into_iter()
        .map(|node| {
            let owner = if node.tags.is_empty() {
                node.user
                    .as_ref()
                    .map(|u| u.name.clone())
                    .unwrap_or_default()
            } else {
                node.tags.join(",")
            };
            let seen = match (node.online, node.last_seen) {
                (true, _) => "online".to_string(),
                (false, Some(at)) => at.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
                (false, None) => "never".to_string(),
            };
            let routes = if node.approved_routes.is_empty() {
                "-".to_string()
            } else {
                node.approved_routes.join(",")
            };
            format!(
                "{}\t{}\t{owner}\t{seen}\t{routes}",
                node.given_name,
                node.ip_addresses.join(",")
            )
        })
        .collect()
}

pub(crate) struct Headscale {
    base: String,
    api_key: String,
    client: reqwest::Client,
}

impl Headscale {
    fn new(base: &str, api_key: &str) -> Self {
        Self {
            base: base.trim_end_matches('/').to_string(),
            api_key: api_key.to_string(),
            client: reqwest::Client::new(),
        }
    }

    /// Prod's ant-switchboard at its ANT_SWITCHBOARD_URL, public, so it answers from anywhere,
    /// with the API key ant-zookeeper keeps with prod's secrets.
    fn prod() -> Result<Self, anyhow::Error> {
        let root = zookeeper_root()?;
        let build_cfg = ant_zookeeper::fs::envs_persist_dir(&root)
            .join(ant_zookeeper::fs::global_envs_file_name("prod"));
        let url = ant_library::env::env_vars_to_map(&build_cfg)
            .with_context(|| format!("reading {}", build_cfg.display()))?
            .remove("ANT_SWITCHBOARD_URL")
            .with_context(|| format!("no ANT_SWITCHBOARD_URL in {}", build_cfg.display()))?;
        let key_file = api_key_path()?;
        let api_key = std::fs::read_to_string(&key_file).with_context(|| {
            format!(
                "no API key at {}: ant-switchboard's api-key.sh makes one",
                key_file.display()
            )
        })?;
        Ok(Self::new(&url, api_key.trim()))
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<Value, anyhow::Error> {
        let res = request
            .bearer_auth(&self.api_key)
            .send()
            .await
            .with_context(|| format!("ant-switchboard at {} unreachable", self.base))?;
        let status = res.status();
        let body = res.text().await?;
        if !status.is_success() {
            anyhow::bail!("ant-switchboard: {status} {body}");
        }
        serde_json::from_str(&body).context("ant-switchboard's answer isn't JSON")
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/v1{path}", self.base)
    }

    async fn nodes(&self) -> Result<Vec<Node>, anyhow::Error> {
        let mut listed = self.send(self.client.get(self.url("/node"))).await?;
        Ok(serde_json::from_value(listed["nodes"].take()).unwrap_or_default())
    }

    /// The id of the user `name`, made if missing.
    async fn user_id(&self, name: &str) -> Result<String, anyhow::Error> {
        let mut listed = self
            .send(self.client.get(self.url("/user")).query(&[("name", name)]))
            .await?;
        let users: Vec<User> = serde_json::from_value(listed["users"].take()).unwrap_or_default();
        if let Some(user) = users.into_iter().find(|u| u.name == name) {
            return Ok(user.id);
        }
        let mut made = self
            .send(
                self.client
                    .post(self.url("/user"))
                    .json(&json!({ "name": name })),
            )
            .await?;
        let user: User = serde_json::from_value(made["user"].take())
            .with_context(|| format!("made user {name}, but headscale gave no user"))?;
        Ok(user.id)
    }

    /// A single-use key, for `user_id`'s laptop or a node tagged `tags`, which belongs to no
    /// user.
    async fn preauth_key(
        &self,
        user_id: Option<&str>,
        tags: &[String],
    ) -> Result<Value, anyhow::Error> {
        let mut request = json!({
            "reusable": false,
            "ephemeral": false,
            "expiration": (Utc::now() + KEY_LIFETIME).to_rfc3339(),
            "aclTags": tags,
        });
        if let Some(id) = user_id {
            request["user"] = Value::String(id.to_string());
        }
        let mut made = self
            .send(self.client.post(self.url("/preauthkey")).json(&request))
            .await?;
        Ok(made["preAuthKey"].take())
    }

    /// Replaces the API key: makes a new one, hands it to `keep`, which writes it, and only then
    /// expires every other key with the new one. If `keep` fails, the old key still works.
    async fn rotate_api_key(
        &self,
        keep: impl FnOnce(&str) -> Result<(), anyhow::Error>,
    ) -> Result<Headscale, anyhow::Error> {
        let made = self
            .send(
                self.client
                    .post(self.url("/apikey"))
                    .json(&json!({ "expiration": (Utc::now() + API_KEY_LIFETIME).to_rfc3339() })),
            )
            .await?;
        let api_key = made["apiKey"]
            .as_str()
            .with_context(|| format!("headscale made an API key with no key: {made}"))?;
        keep(api_key)?;

        let rotated = Headscale::new(&self.base, api_key);
        let listed = rotated
            .send(rotated.client.get(rotated.url("/apikey")))
            .await?;
        for other in listed["apiKeys"].as_array().into_iter().flatten() {
            // Listed as hskey-api-<prefix>-***, the start of the key it names.
            let prefix = other["prefix"].as_str().unwrap_or_default();
            if api_key.starts_with(prefix.trim_end_matches("***")) {
                continue;
            }
            let expired = other["expiration"]
                .as_str()
                .and_then(|at| at.parse::<DateTime<Utc>>().ok())
                .is_some_and(|at| at <= Utc::now());
            if !expired {
                rotated
                    .send(
                        rotated
                            .client
                            .post(rotated.url("/apikey/expire"))
                            .json(&json!({ "id": other["id"] })),
                    )
                    .await?;
            }
        }
        Ok(rotated)
    }

    async fn remove(&self, name: &str) -> Result<(), anyhow::Error> {
        let node = self
            .nodes()
            .await?
            .into_iter()
            .find(|n| n.given_name == name)
            .with_context(|| format!("the tailnet has no node {name}"))?;
        self.send(self.client.delete(self.url(&format!("/node/{}", node.id))))
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod test {
    use std::path::Path;

    use ant_library::services::Services;
    use chrono::{DateTime, Utc};
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, BufReader};

    use super::{joining, policy_users, render_nodes, Headscale, Joining, Node, KEY_LIFETIME};

    fn services() -> Services {
        serde_json::from_value(json!({ "hosts": {
            "antworker001": { "auto_deployable": true, "architecture": "aarch64", "services": [
                { "env": "prod", "project": "ant-tunneler" }
            ] },
            "antworker007": { "auto_deployable": true, "architecture": "aarch64", "services": [
                { "env": "prod", "project": "ant-tunneler",
                  "additional_vars": { "ANT_TUNNELER_ADVERTISE_ROUTES": "192.168.1.0/24" } }
            ] },
            "antworker002": { "auto_deployable": true, "architecture": "aarch64", "services": [
                { "env": "prod", "project": "ant-gateway" }
            ] }
        } }))
        .unwrap()
    }

    fn users() -> Vec<String> {
        vec!["kasparlaptop".to_string()]
    }

    #[test]
    fn joining_a_host() {
        assert_eq!(
            joining(&services(), &users(), "antworker001").unwrap(),
            Joining::Host {
                tags: vec!["tag:host".to_string()]
            }
        );
    }

    #[test]
    fn joining_the_host_advertising_routes_is_a_router_too() {
        assert_eq!(
            joining(&services(), &users(), "antworker007").unwrap(),
            Joining::Host {
                tags: vec!["tag:host".to_string(), "tag:router".to_string()]
            }
        );
    }

    #[test]
    fn joining_a_user_the_policy_names_is_a_laptop() {
        assert_eq!(
            joining(&services(), &users(), "kasparlaptop").unwrap(),
            Joining::Laptop
        );
    }

    /// Its key would never be used.
    #[test]
    fn joining_a_host_without_ant_tunneler_is_refused() {
        let err = joining(&services(), &users(), "antworker002").unwrap_err();

        assert!(err.to_string().contains("ant-tunneler"), "{err}");
    }

    #[test]
    fn joining_a_name_neither_host_nor_user_is_refused() {
        let err = joining(&services(), &users(), "antworker404").unwrap_err();

        assert!(err.to_string().contains("kasparlaptop"), "{err}");
    }

    #[test]
    fn joining_a_name_both_host_and_user_is_refused() {
        let users = vec!["antworker001".to_string()];

        assert!(joining(&services(), &users, "antworker001").is_err());
    }

    #[test]
    fn policy_users_names_each_user_once() {
        let policy = json!({
            "tagOwners": { "tag:host": [] },
            "acls": [
                { "src": ["kasparlaptop@"], "dst": ["tag:host:*", "192.168.1.0/24:*"] },
                { "src": ["tag:host"], "dst": ["kasparlaptop@:13991"] }
            ]
        });

        assert_eq!(policy_users(&policy), ["kasparlaptop"]);
    }

    #[test]
    fn render_nodes_by_name_with_owner_and_last_seen() {
        let seen: DateTime<Utc> = "2026-12-22T10:00:00Z".parse().unwrap();
        let nodes: Vec<Node> = serde_json::from_value(json!([
            { "id": "2", "givenName": "kasparlaptop", "ipAddresses": ["100.64.0.3", "fd7a::3"],
              "user": { "id": "1", "name": "kasparlaptop" }, "online": false, "lastSeen": seen },
            { "id": "1", "givenName": "antworker007", "ipAddresses": ["100.64.0.1"],
              "tags": ["tag:host", "tag:router"], "online": true,
              "approvedRoutes": ["192.168.1.0/24"] }
        ]))
        .unwrap();

        assert_eq!(
            render_nodes(&nodes),
            [
                "antworker007\t100.64.0.1\ttag:host,tag:router\tonline\t192.168.1.0/24",
                "kasparlaptop\t100.64.0.3,fd7a::3\tkasparlaptop\t2026-12-22 10:00:00 UTC\t-",
            ]
        );
    }

    /// A real headscale, from ant-switchboard's Makefile and scripts/throwaway-headscale.sh,
    /// with ant-switchboard's policy. It stops when this drops, and closes the script's stdin.
    struct Throwaway {
        headscale: Headscale,
        _script: tokio::process::Child,
    }

    async fn throwaway() -> Throwaway {
        let switchboard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ant-switchboard");
        // Builds only this machine's headscale, the Makefile wants a host's architecture and an
        // output directory all the same.
        let make = std::process::Command::new("make")
            .arg("-s")
            .arg("-C")
            .arg(&switchboard)
            .args([
                "check-headscale",
                "HASHICORP_ARCH=arm64",
                "BUILD_OUTPUT_DIR=unused",
            ])
            .output()
            .unwrap();
        assert!(
            make.status.success(),
            "{}",
            String::from_utf8_lossy(&make.stderr)
        );
        let bin = String::from_utf8(make.stdout).unwrap();

        let mut script =
            tokio::process::Command::new(switchboard.join("scripts/throwaway-headscale.sh"))
                .arg(bin.trim())
                .arg(switchboard.join("policy.json"))
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
        let mut line = String::new();
        BufReader::new(script.stdout.take().unwrap())
            .read_line(&mut line)
            .await
            .unwrap();
        let (url, api_key) = line.trim().split_once(' ').expect("a URL and an API key");
        Throwaway {
            headscale: Headscale::new(url, api_key),
            _script: script,
        }
    }

    /// A node of `user`, made the way `headscale debug create-node` makes one.
    async fn node(headscale: &Headscale, name: &str, user: &str) {
        let key = format!("hskey-authreq-{:024x}", name.len());
        for (path, body) in [
            (
                "/api/v1/debug/node",
                json!({ "user": user, "key": key, "name": name }),
            ),
            (
                "/api/v1/auth/register",
                json!({ "user": user, "authId": key }),
            ),
        ] {
            let res = headscale
                .client
                .post(format!("{}{path}", headscale.base))
                .bearer_auth(&headscale.api_key)
                .json(&body)
                .send()
                .await
                .unwrap();
            assert!(
                res.status().is_success(),
                "{path}: {}",
                res.text().await.unwrap()
            );
        }
    }

    #[tokio::test]
    async fn laptop_key_is_single_use_for_the_user_made_when_missing() {
        let t = throwaway().await;

        let user_id = t.headscale.user_id("kasparlaptop").await.unwrap();
        let key = t.headscale.preauth_key(Some(&user_id), &[]).await.unwrap();

        assert_eq!(t.headscale.user_id("kasparlaptop").await.unwrap(), user_id);
        assert_eq!(key["user"]["name"], "kasparlaptop");
        assert_eq!(key["reusable"], false);
        assert_eq!(key["ephemeral"], false);
        let expiration: DateTime<Utc> = key["expiration"].as_str().unwrap().parse().unwrap();
        let left = expiration - Utc::now();
        assert!(left <= KEY_LIFETIME && left > KEY_LIFETIME - chrono::TimeDelta::minutes(1));
        assert!(
            key["key"].as_str().unwrap().starts_with("hskey-auth-"),
            "{key}"
        );
    }

    #[tokio::test]
    async fn host_key_carries_the_hosts_tags() {
        let t = throwaway().await;
        let tags = ["tag:host".to_string(), "tag:router".to_string()];

        let key = t.headscale.preauth_key(None, &tags).await.unwrap();

        assert_eq!(key["aclTags"], json!(["tag:host", "tag:router"]));
        assert_eq!(key["reusable"], false);
    }

    /// The new key is the only one that works, so a key that leaked stops working.
    #[tokio::test]
    async fn rotate_api_key_leaves_only_the_new_key() {
        let t = throwaway().await;
        let mut kept = None;

        let rotated = t
            .headscale
            .rotate_api_key(|key| {
                kept = Some(key.to_string());
                Ok(())
            })
            .await
            .unwrap();

        assert_eq!(kept.as_deref(), Some(rotated.api_key.as_str()));
        assert_ne!(rotated.api_key, t.headscale.api_key);
        assert!(rotated.nodes().await.is_ok());
        let refused = t.headscale.nodes().await.unwrap_err().to_string();
        assert!(refused.contains("401"), "{refused}");
    }

    /// The old key is expired only once the new one is kept: a failed write locks no one out.
    #[tokio::test]
    async fn rotate_api_key_keeps_the_old_key_when_the_new_one_isnt_kept() {
        let t = throwaway().await;

        let rotated = t
            .headscale
            .rotate_api_key(|_| anyhow::bail!("disk full"))
            .await;

        assert!(rotated.is_err());
        assert!(t.headscale.nodes().await.is_ok());
    }

    #[tokio::test]
    async fn remove_deletes_the_node_by_name() {
        let t = throwaway().await;
        t.headscale.user_id("kasparlaptop").await.unwrap();
        node(&t.headscale, "antworker010", "kasparlaptop").await;
        node(&t.headscale, "kasparlaptop", "kasparlaptop").await;

        let names = |nodes: Vec<Node>| -> Vec<String> {
            let mut names: Vec<String> = nodes.into_iter().map(|n| n.given_name).collect();
            names.sort();
            names
        };
        assert_eq!(
            names(t.headscale.nodes().await.unwrap()),
            ["antworker010", "kasparlaptop"]
        );

        t.headscale.remove("antworker010").await.unwrap();

        assert_eq!(names(t.headscale.nodes().await.unwrap()), ["kasparlaptop"]);
        assert!(t.headscale.remove("antworker010").await.is_err());
    }
}
