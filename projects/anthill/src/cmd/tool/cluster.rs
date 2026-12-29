//! The typesofants Consul cluster (ant-matchmaker) as it is now: its members and every service's
//! health, and as it was: when members failed, left, joined and led, from its logs.

use std::collections::BTreeMap;

use ant_library::{
    identity,
    sd::{reader::ServiceDiscovery, Role},
    services::host_address,
    tls,
};
use ant_zookeeper::notary;
use anyhow::Context;
use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;

use super::window::{format, Window};
use crate::git::GitState;

/// The typesofants Consul cluster: its members, its services' health, and what happened to its
/// members over time. Asks a server's agent over mutual TLS.
#[derive(clap::Args)]
pub struct ClusterCmd {
    #[command(subcommand)]
    action: Action,

    /// Ask this host's agent, like antworker003, for its own view of the cluster. One of the
    /// servers otherwise.
    #[arg(long, global = true)]
    agent: Option<String>,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Every member, alive, failed or left, servers first, with the Raft leader and voters.
    Members,
    /// Every instance of the typesofants services, or of these, with its health and what its
    /// failing checks say. An instance on a failed node is critical: discovery skips it.
    Services {
        /// Only these services, e.g. ant-archive-storage.
        services: Vec<String>,
    },
    /// When members turned suspect, failed, were removed, left, joined, called elections or
    /// became leader, from ant-matchmaker's logs, and how often each, by member. A day back
    /// unless --since or --from says otherwise.
    Events {
        #[command(flatten)]
        window: Window,

        /// Only what happened to this member, e.g. antworker003.
        #[arg(long)]
        host: Option<String>,
    },
}

pub async fn cluster(cmd: ClusterCmd) -> Result<(), anyhow::Error> {
    match cmd.action {
        Action::Members => {
            let consul = Consul::find(cmd.agent.as_deref()).await?;
            let members: Vec<Member> = consul.get("/v1/agent/members").await?;
            let raft: RaftConfiguration = consul.get("/v1/operator/raft/configuration").await?;
            for line in render_members(&members, &raft.servers) {
                println!("{line}");
            }
        }
        Action::Services { services } => {
            let consul = Consul::find(cmd.agent.as_deref()).await?;
            let names = match services.is_empty() {
                false => services,
                true => {
                    let all: BTreeMap<String, Vec<String>> =
                        consul.get("/v1/catalog/services").await?;
                    all.into_iter()
                        .filter(|(_, tags)| tags.iter().any(|t| t == "typesofants:service"))
                        .map(|(name, _)| name)
                        .collect()
                }
            };
            let mut instances = vec![];
            for name in names {
                let found: Vec<Instance> =
                    consul.get(&format!("/v1/health/service/{name}")).await?;
                instances.extend(found);
            }
            for line in render_services(&instances) {
                println!("{line}");
            }
        }
        Action::Events { window, host } => {
            let range = window
                .range(Utc::now(), Some(TimeDelta::days(1)))?
                .context("events read a range")?;
            let query = r#"{app="ant-matchmaker"} |~ "Suspect|EventMember|starting election|New leader elected|leadership acquired""#;
            let (lines, more) = super::logs::lines(query, &range, 5000).await?;
            if more {
                eprintln!(
                    "Only the newest 5000 lines from {} to {}: a shorter window reads all.",
                    format(range.start),
                    format(range.end)
                );
            }
            let events: Vec<Event> = events(&lines)
                .into_iter()
                .filter(|e| host.as_ref().is_none_or(|h| *h == e.member))
                .collect();
            for line in render_events(&events) {
                println!("{line}");
            }
        }
    }
    Ok(())
}

/// A Consul agent's HTTP API, over mutual TLS as the person at the laptop.
pub(crate) struct Consul {
    base: String,
    client: reqwest::Client,
}

/// The project whose agents serve the API.
const MATCHMAKER: &str = "ant-matchmaker";

impl Consul {
    /// The agent on `host`, or one of the servers the cluster's members join through, from prod's
    /// build.cfg, the first in a random order that answers: every server holds the whole catalog,
    /// and asking them in the order they're listed would send every lookup to the first. Each
    /// agent is ant-matchmaker in the infra role, and its certificate must name it so.
    pub(crate) async fn find(host: Option<&str>) -> Result<Consul, anyhow::Error> {
        let root = GitState::new().context("failed to find git root")?.root;
        let vars = ant_library::env::env_vars_to_map(
            &root.join("projects/ant-zookeeper/dev-fs/dev-fs/envs/prod.build.cfg"),
        )?;
        let port = vars
            .get("ANT_MATCHMAKER_HTTP_PORT")
            .context("no ANT_MATCHMAKER_HTTP_PORT in prod's build.cfg")?;
        let hosts: Vec<String> = match host {
            Some(host) => vec![host_address(host)],
            None => servers(
                vars.get("ANT_MATCHMAKER_RETRY_JOIN_FLAGS")
                    .context("no ANT_MATCHMAKER_RETRY_JOIN_FLAGS in prod's build.cfg")?,
            ),
        };
        let files = notary::person_files(&root).await?;
        let name = identity::service_name(MATCHMAKER, Role::Infra.as_str());
        let base = format!("https://{name}:{port}");
        for host in &hosts {
            let client = tls::client(&files, host)?;
            match client
                .get(format!("{base}/v1/status/leader"))
                .timeout(std::time::Duration::from_secs(5))
                .send()
                .await
            {
                Ok(res) if res.status().is_success() => return Ok(Consul { base, client }),
                Ok(res) => tracing::warn!("{host}'s agent answered {}", res.status()),
                Err(e) => tracing::warn!(
                    "{host}'s agent unreachable: {}",
                    ant_library::errors::chain(&e)
                ),
            }
        }
        anyhow::bail!("no Consul agent answered on {}", hosts.join(", "))
    }

    /// Looks up `role`'s services through this agent.
    pub(crate) fn service_discovery(&self, role: Role) -> ServiceDiscovery {
        ServiceDiscovery::at(self.base.clone(), self.client.clone(), role)
    }

    pub(crate) async fn get<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
    ) -> Result<T, anyhow::Error> {
        let res = self
            .client
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .with_context(|| format!("{}{path}", self.base))?;
        anyhow::ensure!(
            res.status().is_success(),
            "{}{path}: {}",
            self.base,
            res.status()
        );
        Ok(res.json().await?)
    }

    pub(crate) async fn put(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<(), anyhow::Error> {
        let res = self
            .client
            .put(format!("{}{path}", self.base))
            .json(body)
            .send()
            .await
            .with_context(|| format!("{}{path}", self.base))?;
        let status = res.status();
        anyhow::ensure!(
            status.is_success(),
            "{}{path}: {status}: {}",
            self.base,
            res.text().await.unwrap_or_default()
        );
        Ok(())
    }
}

/// The servers' hosts in `join_flags`, `-retry-join <host>:<port>` each, in a random order.
fn servers(join_flags: &str) -> Vec<String> {
    use rand::seq::SliceRandom;
    let mut hosts: Vec<String> = join_flags
        .split_whitespace()
        .filter(|word| *word != "-retry-join")
        .map(|join| join.split(':').next().unwrap_or(join).to_string())
        .collect();
    hosts.shuffle(&mut rand::rng());
    hosts
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RaftConfiguration {
    servers: Vec<RaftServer>,
}

/// A member of the cluster, as /v1/agent/members reports it.
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct Member {
    pub name: String,
    pub addr: String,
    /// 1 alive, 2 leaving, 3 left, 4 failed.
    pub status: u8,
    pub tags: BTreeMap<String, String>,
}

/// A server of the Raft configuration, from /v1/operator/raft/configuration.
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct RaftServer {
    pub node: String,
    pub leader: bool,
    pub voter: bool,
}

/// An instance of a service with its checks, from /v1/health/service/<service>.
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct Instance {
    pub node: InstanceNode,
    pub service: InstanceService,
    pub checks: Vec<Check>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct InstanceNode {
    pub node: String,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct InstanceService {
    pub service: String,
    pub address: String,
    /// None for a service registered without one, whose Port Consul leaves out.
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub meta: BTreeMap<String, String>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct Check {
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub output: String,
}

/// What happened to a member, read from the agents' log lines.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Happened {
    /// An agent stopped hearing from it and asked the others.
    Suspect,
    /// The cluster agreed it's gone.
    Failed,
    /// A server removed it without it asking, like autopilot cleaning up a failed server.
    Removed,
    Left,
    Joined,
    /// It stopped hearing from the leader and called an election.
    StartedElection,
    /// It became the leader.
    Leader,
}

/// One thing that happened to one member, however many agents reported it.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub at: DateTime<Utc>,
    pub member: String,
    pub happened: Happened,
    /// How many agents logged it.
    pub reporters: usize,
}

/// The cluster's members, servers first, with which leads and which vote.
pub fn render_members(members: &[Member], raft: &[RaftServer]) -> Vec<String> {
    let mut members: Vec<&Member> = members.iter().collect();
    let server = |m: &Member| m.tags.get("role").is_some_and(|r| r == "consul");
    members.sort_by(|a, b| server(b).cmp(&server(a)).then(a.name.cmp(&b.name)));
    let rows = members
        .into_iter()
        .map(|m| {
            let status = match m.status {
                1 => "alive",
                2 => "leaving",
                3 => "left",
                4 => "failed",
                _ => "unknown",
            };
            let raft = match raft.iter().find(|r| r.node == m.name) {
                Some(r) if r.leader => "leader",
                Some(r) if r.voter => "voter",
                Some(_) => "non-voter",
                None => "",
            };
            let build = m
                .tags
                .get("build")
                .map(|b| b.split(':').next().unwrap_or(b));
            vec![
                m.name.clone(),
                m.addr.clone(),
                status.to_string(),
                if server(m) { "server" } else { "client" }.to_string(),
                raft.to_string(),
                build.unwrap_or_default().to_string(),
            ]
        })
        .collect();
    super::deployments::columns(rows)
}

/// The worst of an instance's checks: critical, then warning, then passing.
fn health(checks: &[Check]) -> &str {
    ["critical", "warning", "maintenance"]
        .into_iter()
        .find(|bad| checks.iter().any(|c| c.status == *bad))
        .unwrap_or("passing")
}

/// Every instance of the services, its health, and what its failing checks say.
pub fn render_services(instances: &[Instance]) -> Vec<String> {
    let mut instances: Vec<&Instance> = instances.iter().collect();
    instances.sort_by(|a, b| {
        (&a.service.service, &a.node.node).cmp(&(&b.service.service, &b.node.node))
    });
    let rows = instances
        .into_iter()
        .map(|i| {
            // An instance without its own address is reached at its node's.
            let address = match i.service.address.as_str() {
                "" => i.node.node.clone(),
                address => address.to_string(),
            };
            let failing = i
                .checks
                .iter()
                .filter(|c| c.status != "passing")
                .map(|c| {
                    format!(
                        "{}: {}",
                        c.name,
                        c.output.lines().next().unwrap_or("").trim()
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            vec![
                i.service.service.clone(),
                i.node.node.clone(),
                i.service.meta.get("role").cloned().unwrap_or_default(),
                match i.service.port {
                    Some(port) => format!("{address}:{port}"),
                    None => address,
                },
                health(&i.checks).to_string(),
                failing,
            ]
        })
        .collect();
    super::deployments::columns(rows)
}

/// What a line says happened, and to whom: the member it names, or the agent logging it.
fn happened(host: &str, line: &str) -> Option<(String, Happened)> {
    let named = |marker: &str| {
        line.split_once(marker)
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .map(|member| member.to_string())
    };
    let kinds = [
        ("memberlist: Suspect ", Happened::Suspect),
        ("serf: EventMemberFailed: ", Happened::Failed),
        ("serf: EventMemberLeave (forced): ", Happened::Removed),
        ("serf: EventMemberLeave: ", Happened::Left),
        ("serf: EventMemberJoin: ", Happened::Joined),
        ("New leader elected: payload=", Happened::Leader),
    ];
    for (marker, kind) in kinds {
        if let Some(member) = named(marker) {
            return Some((member, kind));
        }
    }
    if line.contains("heartbeat timeout reached, starting election") {
        return Some((host.to_string(), Happened::StartedElection));
    }
    if line.contains("cluster leadership acquired") {
        return Some((host.to_string(), Happened::Leader));
    }
    None
}

/// The events, oldest first, then how many of each happened to each member.
pub fn render_events(events: &[Event]) -> Vec<String> {
    let name = |h: &Happened| match h {
        Happened::Suspect => "suspect",
        Happened::Failed => "failed",
        Happened::Removed => "removed",
        Happened::Left => "left",
        Happened::Joined => "joined",
        Happened::StartedElection => "started an election",
        Happened::Leader => "became leader",
    };
    let mut lines = super::deployments::columns(
        events
            .iter()
            .map(|e| {
                vec![
                    format(e.at),
                    e.member.clone(),
                    name(&e.happened).to_string(),
                    match e.reporters {
                        1 => String::new(),
                        n => format!("({n} agents)"),
                    },
                ]
            })
            .collect(),
    );
    let mut counts: BTreeMap<&str, BTreeMap<&Happened, usize>> = BTreeMap::new();
    for e in events {
        *counts
            .entry(&e.member)
            .or_default()
            .entry(&e.happened)
            .or_default() += 1;
    }
    if !counts.is_empty() {
        lines.push(String::new());
    }
    for (member, happened) in counts {
        let summary: Vec<String> = happened
            .iter()
            .map(|(h, n)| format!("{n} {}", name(h)))
            .collect();
        lines.push(format!("{member}: {}", summary.join(", ")));
    }
    lines
}

/// An event still taking reports: other agents logging the same thing within a minute of the
/// last.
struct Open {
    /// Its index in the events.
    index: usize,
    reporters: Vec<String>,
    last: DateTime<Utc>,
}

/// The events in agents' log lines, (time, the reporting host, line), each once: the same thing
/// to the same member, logged by several agents within a minute, is one event.
pub fn events(lines: &[(DateTime<Utc>, String, String)]) -> Vec<Event> {
    let mut lines: Vec<&(DateTime<Utc>, String, String)> = lines.iter().collect();
    lines.sort_by_key(|(at, _, _)| *at);

    let mut events: Vec<Event> = vec![];
    let mut open: BTreeMap<(String, Happened), Open> = BTreeMap::new();
    for (at, host, line) in lines {
        let Some((member, kind)) = happened(host, line) else {
            continue;
        };
        let key = (member.clone(), kind.clone());
        match open.get_mut(&key) {
            Some(event) if *at - event.last <= chrono::TimeDelta::minutes(1) => {
                if !event.reporters.contains(host) {
                    event.reporters.push(host.clone());
                    events[event.index].reporters = event.reporters.len();
                }
                event.last = *at;
            }
            _ => {
                events.push(Event {
                    at: *at,
                    member,
                    happened: kind,
                    reporters: 1,
                });
                open.insert(
                    key,
                    Open {
                        index: events.len() - 1,
                        reporters: vec![host.clone()],
                        last: *at,
                    },
                );
            }
        }
    }
    events
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn servers_are_the_hosts_every_member_joins_through() {
        let mut hosts = servers(
            "-retry-join antworker001.hosts.typesofants.org:3246 \
             -retry-join antworker003.hosts.typesofants.org:3246",
        );
        hosts.sort();
        assert_eq!(
            hosts,
            [
                "antworker001.hosts.typesofants.org",
                "antworker003.hosts.typesofants.org"
            ]
        );
    }

    fn member(name: &str, status: u8, role: &str) -> Member {
        Member {
            name: name.to_string(),
            addr: "192.168.1.162".to_string(),
            status,
            tags: BTreeMap::from([
                ("role".to_string(), role.to_string()),
                ("build".to_string(), "1.20.0:cddc6181".to_string()),
            ]),
        }
    }

    #[test]
    fn members_show_who_failed_and_who_leads() {
        let members = vec![
            member("antworker005", 1, "node"),
            member("antworker003", 4, "consul"),
            member("antworker004", 1, "consul"),
        ];
        let raft = vec![
            RaftServer {
                node: "antworker004".to_string(),
                leader: true,
                voter: true,
            },
            RaftServer {
                node: "antworker003".to_string(),
                leader: false,
                voter: true,
            },
        ];

        let lines = render_members(&members, &raft);

        assert_eq!(lines.len(), 3, "{lines:#?}");
        assert!(
            lines[0].starts_with("antworker003"),
            "servers first: {lines:#?}"
        );
        assert!(
            lines[0].contains("failed") && lines[0].contains("server"),
            "{lines:#?}"
        );
        assert!(
            lines[1].contains("antworker004") && lines[1].contains("leader"),
            "{lines:#?}"
        );
        assert!(
            lines[2].contains("antworker005") && lines[2].contains("client"),
            "{lines:#?}"
        );
        assert!(lines[2].contains("alive"), "{lines:#?}");
    }

    #[test]
    fn services_show_a_failing_check_and_what_it_said() {
        let instances: Vec<Instance> = serde_json::from_value(serde_json::json!([
            {
                "Node": { "Node": "antworker003" },
                "Service": { "Service": "ant-archive-storage", "Address": "", "Port": 3253, "Meta": { "role": "prod" } },
                "Checks": [{ "Name": "Serf Health Status", "Status": "critical", "Output": "Agent not live or unreachable" }]
            },
            {
                "Node": { "Node": "antworker005" },
                "Service": { "Service": "ant-archive-storage", "Address": "", "Port": 3253, "Meta": { "role": "prod" } },
                "Checks": [{ "Name": "Serf Health Status", "Status": "passing", "Output": "Agent alive and reachable" }]
            }
        ]))
        .unwrap();

        let lines = render_services(&instances);

        let on_003 = lines.iter().find(|l| l.contains("antworker003")).unwrap();
        assert!(on_003.contains("critical"), "{lines:#?}");
        assert!(
            on_003.contains("Serf Health Status: Agent not live or unreachable"),
            "{lines:#?}"
        );
        let on_005 = lines.iter().find(|l| l.contains("antworker005")).unwrap();
        assert!(
            on_005.contains("passing") && !on_005.contains("Agent alive"),
            "{lines:#?}"
        );
    }

    /// Consul leaves Port out of a service registered without one, like ant-lumberjack, which has
    /// only a metrics port. It's shown at its address alone.
    #[test]
    fn services_show_an_instance_without_a_port() {
        let instances: Vec<Instance> = serde_json::from_value(serde_json::json!([
            {
                "Node": { "Node": "antworker001" },
                "Service": { "Service": "ant-lumberjack", "Address": "", "Meta": { "metrics_port": "3269", "role": "infra" } },
                "Checks": [{ "Name": "Serf Health Status", "Status": "passing", "Output": "Agent alive and reachable" }]
            }
        ]))
        .unwrap();

        let lines = render_services(&instances);

        let line = lines.iter().find(|l| l.contains("ant-lumberjack")).unwrap();
        assert!(line.contains("antworker001"), "{lines:#?}");
        assert!(!line.contains("antworker001:"), "{lines:#?}");
    }

    fn at(time: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(time)
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn events_are_read_once_however_many_agents_logged_them() {
        let line =
            |time: &str, host: &str, text: &str| (at(time), host.to_string(), text.to_string());
        let lines = vec![
            line("2026-12-12T07:22:22.720Z", "antworker007", "[INFO]  agent.client.memberlist.lan: memberlist: Suspect antworker003 has failed, no acks received"),
            line("2026-12-12T07:22:22.923Z", "antworker001", "[INFO]  agent.server.memberlist.lan: memberlist: Suspect antworker003 has failed, no acks received"),
            line("2026-12-12T07:22:26.726Z", "antworker007", "[INFO]  agent.client.serf.lan: serf: EventMemberFailed: antworker003 192.168.1.162"),
            line("2026-12-12T07:22:26.922Z", "antworker004", "[INFO]  agent.server.serf.lan: serf: EventMemberFailed: antworker003 192.168.1.162"),
            line("2026-12-12T07:22:33.415Z", "antworker004", "[INFO]  agent.server.serf.lan: serf: EventMemberLeave (forced): antworker003 192.168.1.162"),
            line("2026-12-12T07:22:39.882Z", "antworker004", "[INFO]  agent.server.raft.logstore.verifier: verification checksum OK: leaderChecksum=3d09c"),
            line("2026-12-12T07:22:40.328Z", "antworker003", "[WARN]  agent.server.raft: heartbeat timeout reached, starting election: last-leader-addr=192.168.1.166:3247"),
            line("2026-12-12T07:22:42.110Z", "antworker001", "[INFO]  agent.server.serf.lan: serf: EventMemberJoin: antworker003 192.168.1.162"),
            // An hour later it fails again: another event, not the same one.
            line("2026-12-12T08:24:10.000Z", "antworker001", "[INFO]  agent.server.serf.lan: serf: EventMemberFailed: antworker003 192.168.1.162"),
        ];

        let events = events(&lines);

        let what: Vec<(Happened, usize)> = events
            .iter()
            .map(|e| (e.happened.clone(), e.reporters))
            .collect();
        assert_eq!(
            what,
            vec![
                (Happened::Suspect, 2),
                (Happened::Failed, 2),
                (Happened::Removed, 1),
                (Happened::StartedElection, 1),
                (Happened::Joined, 1),
                (Happened::Failed, 1),
            ]
        );
        assert!(
            events.iter().all(|e| e.member == "antworker003"),
            "{events:#?}"
        );
        assert_eq!(
            events[0].at,
            at("2026-12-12T07:22:22.720Z"),
            "the first report's time"
        );
    }
}
