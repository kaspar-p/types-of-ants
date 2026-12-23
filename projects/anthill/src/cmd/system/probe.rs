//! What each host is: its hardware, OS, kernel and what they can do, learned over SSH by
//! `probe.sh` and kept in `images/hosts.describe.json`, the fleet's host knowledge.

use std::{
    collections::BTreeMap,
    io::ErrorKind,
    process::Stdio,
    time::{Duration, Instant},
};

use ant_library::services::{host_address, host_id, Services};
use anyhow::Context;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;

use crate::git::GitState;

/// Learns what each host is: its hardware, OS, kernel, and which systemd, Docker and eBPF features
/// work there, tried with throwaway units, with how fast it is and how healthy. Each host's facts
/// replace what images/hosts.describe.json knew of it; a host that fails keeps what was known.
/// Probes every host at once, and asks once for the ant user's sudo password, the same on every
/// host.
#[derive(clap::Args)]
pub struct ProbeCmd {
    /// The hosts to probe, each as 008, antworker008 or antworker008.hosts.typesofants.org.
    /// Without any, every host ant-host-agent deploys to.
    hosts: Vec<String>,

    /// The tests to run, comma-separated, each named by the key it writes, like
    /// `performance_approximately.cpu,health`. Only their keys are replaced. Without any, every
    /// test.
    #[arg(long, value_delimiter = ',')]
    test: Vec<String>,
}

/// The version of `images/hosts.describe.json`'s shape.
const SCHEMA_VERSION: &str = "1";

/// The fleet's host knowledge, from the repository's root.
const DESCRIBE_PATH: &str = "images/hosts.describe.json";

/// Run on each host as root.
const PROBE_SH: &str = include_str!("probe.sh");

/// Run by the ant user's login shell. It reads the password's line, the tests' line, then the
/// script, from stdin, and hands only the password to sudo: the script's own stdin is then empty,
/// so nothing it runs can read the script, or the password. The tests are the script's arguments,
/// names from its table that split on spaces.
const REMOTE_COMMAND: &str = r#"IFS= read -r password; IFS= read -r tests; script="$(cat)"; printf '%s\n' "$password" | sudo -S -p '' bash -c "$script" probe-host $tests"#;

/// The tests probe.sh runs, in order, as `(name, function)`: its `TESTS` table, each line
/// `"<name> <function>"`.
pub(crate) fn tests() -> Vec<(&'static str, &'static str)> {
    PROBE_SH
        .split_once("\nTESTS=(\n")
        .and_then(|(_, rest)| rest.split_once("\n)\n"))
        .expect("probe.sh has a TESTS table")
        .0
        .lines()
        .map(|line| {
            line.trim()
                .trim_matches('"')
                .split_once(' ')
                .expect("a test is a name and a function")
        })
        .collect()
}

/// The tests asked for, in the order probe.sh runs them, each once. A name probe.sh has no test
/// for is refused, before anything runs.
pub(crate) fn selected_tests(asked: &[String]) -> Result<Vec<&'static str>, anyhow::Error> {
    let tests = tests();
    let unknown: Vec<&String> = asked
        .iter()
        .filter(|name| !tests.iter().any(|(test, _)| test == name))
        .collect();
    let names: Vec<&str> = tests.iter().map(|(name, _)| *name).collect();
    anyhow::ensure!(
        unknown.is_empty(),
        "no test named {}, the tests are {}",
        unknown
            .iter()
            .map(|name| name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        names.join(", ")
    );
    Ok(names
        .into_iter()
        .filter(|name| asked.iter().any(|asked| asked == name))
        .collect())
}

pub async fn probe(cmd: ProbeCmd) -> Result<(), anyhow::Error> {
    let root = GitState::new().context("failed to find git root")?.root;
    let mut hosts: Vec<String> = match cmd.hosts.is_empty() {
        true => fleet(
            &Services::from_path(&root.join("services.json")).context("reading services.json")?,
        ),
        false => cmd.hosts.iter().map(|host| host_id(host)).collect(),
    };
    hosts.sort();
    hosts.dedup();
    let tests = selected_tests(&cmd.test)?;

    let password = rpassword::prompt_password("sudo password for ant: ")
        .context("reading the sudo password")?;
    tracing::info!("Probing {} host(s)...", hosts.len());
    let outcomes =
        futures::future::join_all(hosts.iter().map(|host| probe_host(host, &password, &tests)))
            .await;

    let mut probed = vec![];
    let mut failed = 0;
    for (host, (took, result)) in hosts.iter().zip(outcomes) {
        let outcome = match result {
            Ok(facts) => {
                probed.push((host.clone(), facts));
                Outcome::Probed(took)
            }
            Err(why) => {
                failed += 1;
                Outcome::Failed(why)
            }
        };
        println!("{}", report_line(&host_address(host), &outcome));
    }

    if !probed.is_empty() {
        let path = root.join(DESCRIBE_PATH);
        let existing = match std::fs::read_to_string(&path) {
            Ok(content) => serde_json::from_str(&content)
                .with_context(|| format!("parsing {DESCRIBE_PATH}"))?,
            Err(e) if e.kind() == ErrorKind::NotFound => Describe::default(),
            Err(e) => return Err(e).with_context(|| format!("reading {DESCRIBE_PATH}")),
        };
        let merged = serde_json::to_string_pretty(&merge(existing, probed, &tests))?;
        std::fs::write(&path, merged + "\n").with_context(|| format!("writing {DESCRIBE_PATH}"))?;
        tracing::info!("Wrote {}", path.display());
    }

    anyhow::ensure!(failed == 0, "{failed} of {} host(s) failed", hosts.len());
    Ok(())
}

/// Runs probe.sh on `host` as root, over SSH.
async fn probe_host(
    host: &str,
    password: &str,
    tests: &[&str],
) -> (Duration, Result<Node, String>) {
    let started = Instant::now();
    let result = run_probe(host, password, tests).await;
    (started.elapsed(), result)
}

async fn run_probe(host: &str, password: &str, tests: &[&str]) -> Result<Node, String> {
    let home = std::env::var("HOME").map_err(|_| "HOME is not set".to_string())?;
    let mut child = tokio::process::Command::new("ssh")
        // An unknown host key or a missing key fails, never prompts.
        .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-i"])
        .arg(format!("{home}/.ssh/id_typesofants_ed25519"))
        .arg(format!("ant@{}", host_address(host)))
        .arg(REMOTE_COMMAND)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("running ssh: {e}"))?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    stdin
        .write_all(format!("{password}\n{}\n{PROBE_SH}", tests.join(" ")).as_bytes())
        .await
        .map_err(|e| format!("writing to ssh: {e}"))?;
    drop(stdin);

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| format!("waiting on ssh: {e}"))?;
    if !output.status.success() {
        return Err(failure(
            &String::from_utf8_lossy(&output.stderr),
            output.status.code(),
        ));
    }
    parse(&String::from_utf8_lossy(&output.stdout)).map_err(|e| format!("{e:#}"))
}

/// One host's facts, as `probe.sh` reports them: every leaf a string, a key ending in `[]` a list.
#[derive(Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub(crate) enum Node {
    Leaf(String),
    List(Vec<String>),
    Map(BTreeMap<String, Node>),
}

/// `images/hosts.describe.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Describe {
    pub schema_version: String,
    pub hosts: BTreeMap<String, Value>,
}

/// How one host's probe went.
pub(crate) enum Outcome {
    Probed(Duration),
    Failed(String),
}

/// The hosts probed when none is named: every host ant-host-agent deploys to.
pub(crate) fn fleet(services: &Services) -> Vec<String> {
    let mut hosts: Vec<String> = services
        .hosts
        .iter()
        .filter(|(_, host)| !host.ineligible_for_deployments())
        .map(|(id, _)| id.clone())
        .collect();
    hosts.sort();
    hosts
}

/// `probe.sh`'s output, `key<TAB>value` lines, as one tree. A dot nests a key, and a key ending in
/// `[]` appends to a list.
pub(crate) fn parse(output: &str) -> Result<Node, anyhow::Error> {
    let mut root = BTreeMap::new();
    for (number, line) in output.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let (key, value) = line
            .split_once('\t')
            .with_context(|| format!("line {}, {line:?}, has no tab", number + 1))?;
        let (path, list) = match key.strip_suffix("[]") {
            Some(path) => (path, true),
            None => (key, false),
        };
        insert(&mut root, path, value, list).with_context(|| format!("line {}", number + 1))?;
    }
    Ok(Node::Map(root))
}

fn insert(
    root: &mut BTreeMap<String, Node>,
    path: &str,
    value: &str,
    list: bool,
) -> Result<(), anyhow::Error> {
    let mut map = root;
    let mut parts = path.split('.').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return match (map.get_mut(part), list) {
                (None, false) => {
                    map.insert(part.to_string(), Node::Leaf(value.to_string()));
                    Ok(())
                }
                (None, true) => {
                    map.insert(part.to_string(), Node::List(vec![value.to_string()]));
                    Ok(())
                }
                (Some(Node::List(values)), true) => {
                    values.push(value.to_string());
                    Ok(())
                }
                (Some(_), _) => anyhow::bail!("{path} is given twice, or as both a list and not"),
            };
        }
        let next = map
            .entry(part.to_string())
            .or_insert_with(|| Node::Map(BTreeMap::new()));
        map = match next {
            Node::Map(map) => map,
            _ => anyhow::bail!("{path} is under a value, not a section"),
        };
    }
    anyhow::bail!("{path:?} is an empty key")
}

/// The host knowledge with each probed host's facts replacing what was known of it. A host that
/// failed keeps what was known, so probing again never loses anything. With `tests`, only their
/// keys are replaced, and what the probe says of itself, like when it ran; without, all of a host.
pub(crate) fn merge(existing: Describe, probed: Vec<(String, Node)>, tests: &[&str]) -> Describe {
    let mut hosts = existing.hosts;
    for (host, facts) in probed {
        let facts = serde_json::to_value(facts).expect("a tree of strings serializes");
        let merged = match tests.is_empty() {
            true => facts,
            false => {
                let mut known = hosts.remove(&host).unwrap_or_else(|| json!({}));
                replace_tests(&mut known, &facts, tests);
                known
            }
        };
        hosts.insert(host, merged);
    }
    Describe {
        schema_version: SCHEMA_VERSION.to_string(),
        hosts,
    }
}

/// Replaces each test's key in `known` with what `facts` has there, or removes it when the test
/// found nothing, and takes the probe's own top-level facts, which aren't any test's.
fn replace_tests(known: &mut Value, facts: &Value, tests: &[&str]) {
    let tested: Vec<&str> = tests
        .iter()
        .map(|test| test.split('.').next().expect("split yields one"))
        .collect();
    if let (Value::Object(known), Value::Object(facts)) = (&mut *known, facts) {
        for (key, value) in facts {
            if value.is_string() && !tested.contains(&key.as_str()) {
                known.insert(key.clone(), value.clone());
            }
        }
    }
    for test in tests {
        let path: Vec<&str> = test.split('.').collect();
        let found = path.iter().try_fold(facts, |node, part| node.get(part));
        let (last, parents) = path.split_last().expect("a test has a name");
        let mut node = &mut *known;
        for part in parents {
            node = node
                .as_object_mut()
                .expect("a host's facts are sections")
                .entry(part.to_string())
                .or_insert_with(|| json!({}));
        }
        let section = node.as_object_mut().expect("a test's parent is a section");
        match found {
            Some(value) => section.insert(last.to_string(), value.clone()),
            None => section.remove(*last),
        };
    }
}

/// One line per host, as `ah system probe` reports it.
pub(crate) fn report_line(address: &str, outcome: &Outcome) -> String {
    match outcome {
        Outcome::Probed(took) => format!("{address} probed {}ms", took.as_millis()),
        Outcome::Failed(why) => format!("{address} failed {why}"),
    }
}

/// Why a probe failed: the last thing ssh, sudo or the script said, or how it exited.
pub(crate) fn failure(stderr: &str, status: Option<i32>) -> String {
    match stderr.lines().map(str::trim).rfind(|line| !line.is_empty()) {
        Some(line) => line.to_string(),
        None => match status {
            Some(code) => format!("exit {code}"),
            None => "killed by a signal".to_string(),
        },
    }
}

#[cfg(test)]
mod test {
    use std::{collections::BTreeMap, time::Duration};

    use ant_library::services::Services;
    use serde_json::json;

    use super::{
        failure, fleet, merge, parse, report_line, selected_tests, tests, Describe, Node, Outcome,
        PROBE_SH,
    };

    fn leaf(value: &str) -> Node {
        Node::Leaf(value.to_string())
    }

    #[test]
    fn fleet_is_every_active_deployable_host_in_order() {
        let services: Services = serde_json::from_value(json!({
            "hosts": {
                "antworker002": { "auto_deployable": true, "architecture": "aarch64", "services": [] },
                "antworker001": { "auto_deployable": true, "architecture": "aarch64", "services": [] },
                "antworker000": {
                    "inactive": true, "auto_deployable": true, "architecture": "aarch64", "services": []
                },
                "greg01": { "auto_deployable": false, "architecture": "x86_64", "services": [] }
            }
        }))
        .unwrap();

        assert_eq!(fleet(&services), vec!["antworker001", "antworker002"]);
    }

    #[test]
    fn parse_nests_dotted_keys() {
        let node =
            parse("host\tantworker001\nkernel.config.CONFIG_BPF_SYSCALL\ty\nkernel.btf\ttrue\n")
                .unwrap();

        assert_eq!(
            node,
            Node::Map(BTreeMap::from([
                ("host".to_string(), leaf("antworker001")),
                (
                    "kernel".to_string(),
                    Node::Map(BTreeMap::from([
                        ("btf".to_string(), leaf("true")),
                        (
                            "config".to_string(),
                            Node::Map(BTreeMap::from([(
                                "CONFIG_BPF_SYSCALL".to_string(),
                                leaf("y")
                            )]))
                        ),
                    ]))
                ),
            ]))
        );
    }

    #[test]
    fn parse_appends_to_lists_in_order() {
        let node = parse("cgroups.controllers[]\tmemory\ncgroups.controllers[]\tcpu\n").unwrap();

        assert_eq!(
            serde_json::to_value(&node).unwrap(),
            json!({ "cgroups": { "controllers": ["memory", "cpu"] } })
        );
    }

    #[test]
    fn parse_keeps_tabs_after_the_first_in_the_value() {
        let node = parse("sshd.effective.allowusers\tant\tother\n").unwrap();

        assert_eq!(
            serde_json::to_value(&node).unwrap(),
            json!({ "sshd": { "effective": { "allowusers": "ant\tother" } } })
        );
    }

    #[test]
    fn parse_refuses_a_line_without_a_tab() {
        let err = parse("host\tantworker001\nnot a fact\n").unwrap_err();

        assert!(format!("{err:#}").contains("line 2"), "{err:#}");
    }

    #[test]
    fn parse_refuses_a_key_that_is_both_a_value_and_a_section() {
        let err = parse("kernel\t6.1\nkernel.btf\ttrue\n").unwrap_err();

        assert!(format!("{err:#}").contains("kernel.btf"), "{err:#}");
    }

    #[test]
    fn parse_refuses_a_key_given_twice() {
        let err = parse("host\ta\nhost\tb\n").unwrap_err();

        assert!(format!("{err:#}").contains("host"), "{err:#}");
    }

    #[test]
    fn tests_are_probe_shs_table_each_naming_a_function_it_defines() {
        let tests = tests();

        assert!(
            tests.iter().any(|(name, _)| *name == "hardware"),
            "{tests:?}"
        );
        assert!(
            tests
                .iter()
                .any(|(name, _)| *name == "performance_approximately.cpu"),
            "{tests:?}"
        );
        for (name, function) in &tests {
            assert!(
                PROBE_SH.contains(&format!("function {function}() {{")),
                "{name}'s {function} isn't defined in probe.sh"
            );
        }
    }

    #[test]
    fn selected_tests_refuses_a_name_probe_sh_has_no_test_for() {
        let err = selected_tests(&["health".to_string(), "cpu_typo".to_string()]).unwrap_err();

        assert!(format!("{err:#}").contains("cpu_typo"), "{err:#}");
        assert!(format!("{err:#}").contains("health"), "{err:#}");
    }

    #[test]
    fn selected_tests_keeps_probe_shs_order_once_each() {
        let selected = selected_tests(&[
            "health".to_string(),
            "performance_approximately.cpu".to_string(),
            "health".to_string(),
        ])
        .unwrap();

        assert_eq!(selected, vec!["performance_approximately.cpu", "health"]);
    }

    #[test]
    fn merge_with_tests_replaces_only_their_keys() {
        let existing = Describe {
            schema_version: "1".to_string(),
            hosts: BTreeMap::from([(
                "antworker001".to_string(),
                json!({
                    "host": "antworker001",
                    "observed_at": "2026-12-01",
                    "hardware": { "machine": "aarch64" },
                    "health": { "uptime_days": "3", "failed_units": ["old.service"] },
                    "performance_approximately": {
                        "cpu": { "single_core_ms": "900" },
                        "storage": { "fsync_4k_ms": { "p50": "4" } }
                    }
                }),
            )]),
        };

        let merged = merge(
            existing,
            vec![(
                "antworker001".to_string(),
                parse(
                    "host\tantworker001\nobserved_at\t2026-12-23\nhealth.uptime_days\t45\n\
                     performance_approximately.cpu.single_core_ms\t880\n",
                )
                .unwrap(),
            )],
            &["performance_approximately.cpu", "health"],
        );

        assert_eq!(
            merged.hosts["antworker001"],
            json!({
                "host": "antworker001",
                "observed_at": "2026-12-23",
                "hardware": { "machine": "aarch64" },
                "health": { "uptime_days": "45" },
                "performance_approximately": {
                    "cpu": { "single_core_ms": "880" },
                    "storage": { "fsync_4k_ms": { "p50": "4" } }
                }
            })
        );
    }

    #[test]
    fn merge_with_tests_into_a_new_host_writes_what_they_found() {
        let merged = merge(
            Describe::default(),
            vec![(
                "antworker009".to_string(),
                parse("host\tantworker009\nhealth.uptime_days\t1\n").unwrap(),
            )],
            &["health"],
        );

        assert_eq!(
            merged.hosts["antworker009"],
            json!({ "host": "antworker009", "health": { "uptime_days": "1" } })
        );
    }

    #[test]
    fn merge_replaces_probed_hosts_and_keeps_the_rest() {
        let existing = Describe {
            schema_version: "1".to_string(),
            hosts: BTreeMap::from([
                ("antworker001".to_string(), json!({ "host": "old" })),
                ("antworker002".to_string(), json!({ "host": "kept" })),
            ]),
        };

        let merged = merge(
            existing,
            vec![
                ("antworker001".to_string(), parse("host\tnew\n").unwrap()),
                ("antworker003".to_string(), parse("host\tadded\n").unwrap()),
            ],
            &[],
        );

        assert_eq!(
            serde_json::to_value(&merged).unwrap(),
            json!({
                "schema_version": "1",
                "hosts": {
                    "antworker001": { "host": "new" },
                    "antworker002": { "host": "kept" },
                    "antworker003": { "host": "added" }
                }
            })
        );
    }

    #[test]
    fn merge_into_nothing_starts_the_schema() {
        let merged = merge(
            Describe::default(),
            vec![("antworker001".to_string(), parse("host\tnew\n").unwrap())],
            &[],
        );

        assert_eq!(merged.schema_version, "1");
    }

    #[test]
    fn report_line_says_how_long_a_probe_took() {
        let line = report_line(
            "antworker001.hosts.typesofants.org",
            &Outcome::Probed(Duration::from_millis(1234)),
        );

        assert_eq!(line, "antworker001.hosts.typesofants.org probed 1234ms");
    }

    #[test]
    fn report_line_says_why_a_probe_failed() {
        let line = report_line(
            "antworker008.hosts.typesofants.org",
            &Outcome::Failed("Connection timed out".to_string()),
        );

        assert_eq!(
            line,
            "antworker008.hosts.typesofants.org failed Connection timed out"
        );
    }

    #[test]
    fn failure_is_the_last_line_said() {
        let stderr = "[antworker001] hardware\nsudo: 1 incorrect password attempt\n\n";

        assert_eq!(
            failure(stderr, Some(1)),
            "sudo: 1 incorrect password attempt"
        );
    }

    #[test]
    fn failure_without_a_word_is_how_it_exited() {
        assert_eq!(failure("", Some(255)), "exit 255");
        assert_eq!(failure("  \n", None), "killed by a signal");
    }
}
