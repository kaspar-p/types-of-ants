use std::collections::BTreeSet;

use anthill_manifest::AnthillManifest;
use anyhow::Context;
use chrono::{TimeDelta, Utc};
use clap_complete::engine::ArgValueCompleter;
use serde::Deserialize;

use super::series::{self, Steps};
use super::window::{format, Window};
use super::{prod_client, prod_url};
use crate::complete::complete_projects;
use crate::git::GitState;

/// Logs from ant-sawmill (Loki): lines, or how many there were each step.
#[derive(clap::Args)]
pub struct LogsCmd {
    /// Services whose logs to read, each "service" or "service:env", all in one environment.
    /// Environment defaults to "prod". Examples:
    ///   ant-archive
    ///   ant-gateway:beta
    ///   ant-looking-pretty ant-on-the-web ant-data-farm
    #[arg(required = true, add = ArgValueCompleter::new(complete_projects))]
    services: Vec<String>,

    #[command(flatten)]
    window: Window,

    /// The most recent lines to print.
    #[arg(long, default_value_t = 100)]
    limit: usize,

    /// Only lines matching this regex, e.g. "ANT-ERR-146|vacuum".
    #[arg(long, short)]
    grep: Option<String>,

    /// Leave out lines matching this regex, e.g. "/metrics|ant-monitor-fe".
    #[arg(long, short = 'v')]
    exclude: Option<String>,

    /// LogQL stages after the filters, e.g. '| json | status="499"' to read a field of JSON lines.
    #[arg(long, short)]
    pipeline: Option<String>,

    /// Only this host's lines, e.g. antworker004.
    #[arg(long)]
    host: Option<String>,

    /// Only lines of this level: trace, debug, info, warn, error or unknown.
    #[arg(long)]
    level: Option<String>,

    /// How many lines there were each step, in place of the lines.
    #[arg(long)]
    stats: bool,

    /// With --stats, a count per value of these labels, e.g. "host,level", or "status" after
    /// `--pipeline '| json'`.
    #[arg(long, requires = "stats")]
    by: Option<String>,

    #[command(flatten)]
    steps: Steps,
}

pub async fn logs(cmd: LogsCmd) -> Result<(), anyhow::Error> {
    let env = env(&cmd.services)?;
    let sawmill = sawmill_url(&env)?;
    let query = logql(&selector(&cmd.services, &cmd)?, &cmd);
    let range = cmd
        .window
        .range(Utc::now(), Some(TimeDelta::hours(1)))?
        .context("logs read a range")?;
    // Dev's own ant-sawmill is plain HTTP on the laptop, prod's is behind ant-gateway.
    let client = match env.as_str() {
        "dev" => reqwest::Client::new(),
        _ => prod_client().await?,
    }
    .get(format!("{sawmill}/loki/api/v1/query_range"));

    if cmd.stats {
        let how = cmd.steps.render(&range)?;
        let query = stats(&query, cmd.by.as_deref(), how.step);
        let answer: QueryResponse<series::Answer> = send(
            client.query(&[
                ("query", query.as_str()),
                ("start", &range.start.to_rfc3339()),
                ("end", &range.end.to_rfc3339()),
                ("step", &how.step.num_seconds().to_string()),
            ]),
            &query,
        )
        .await?;
        let lines = series::render(answer.data, &how);
        if lines.is_empty() {
            eprintln!(
                "No lines for {query} from {} to {}.",
                format(range.start),
                format(range.end)
            );
        }
        for line in lines {
            println!("{line}");
        }
        return Ok(());
    }

    let answer: QueryResponse<Streams> = send(
        client.query(&[
            ("query", query.as_str()),
            ("start", &range.start.to_rfc3339()),
            ("end", &range.end.to_rfc3339()),
            ("limit", &cmd.limit.to_string()),
            ("direction", "backward"),
        ]),
        &query,
    )
    .await?;
    let lines = render(answer.data, cmd.services.len() > 1);
    if lines.is_empty() {
        eprintln!(
            "No lines for {query} from {} to {}.",
            format(range.start),
            format(range.end)
        );
    }
    for line in lines {
        println!("{line}");
    }
    Ok(())
}

/// Lines matching `query` in prod's ant-sawmill, (time, host, line), oldest first: the newest
/// `limit` of them, and whether there were more.
pub(super) async fn lines(
    query: &str,
    range: &super::window::Range,
    limit: usize,
) -> Result<(Vec<(chrono::DateTime<Utc>, String, String)>, bool), anyhow::Error> {
    let answer: QueryResponse<Streams> = send(
        prod_client()
            .await?
            .get(format!(
                "{}/loki/api/v1/query_range",
                prod_url("ant-sawmill")?
            ))
            .query(&[
                ("query", query),
                ("start", &range.start.to_rfc3339()),
                ("end", &range.end.to_rfc3339()),
                ("limit", &limit.to_string()),
                ("direction", "backward"),
            ]),
        query,
    )
    .await?;
    let mut lines: Vec<(chrono::DateTime<Utc>, String, String)> = answer
        .data
        .result
        .into_iter()
        .flat_map(|stream| {
            let host = stream.stream.get("host").cloned().unwrap_or_default();
            stream.values.into_iter().map(move |(nanos, line)| {
                let at = chrono::DateTime::from_timestamp_nanos(nanos.parse().unwrap_or_default());
                (at, host.clone(), line)
            })
        })
        .collect();
    lines.sort_by_key(|(at, _, _)| *at);
    let more = lines.len() >= limit;
    Ok((lines, more))
}

async fn send<T: serde::de::DeserializeOwned>(
    request: reqwest::RequestBuilder,
    query: &str,
) -> Result<T, anyhow::Error> {
    let res = request.send().await.context("ant-sawmill unreachable")?;
    if !res.status().is_success() {
        anyhow::bail!("{query}: {} {}", res.status(), res.text().await?);
    }
    res.json().await.context("ant-sawmill's answer")
}

/// Parses "service" or "service:env" into (service, env).
fn parse_arg(input: &str) -> (String, String) {
    match input.split_once(':') {
        Some((service, env)) => (service.to_string(), env.to_string()),
        None => (input.to_string(), "prod".to_string()),
    }
}

/// The one environment every service is read in.
fn env(services: &[String]) -> Result<String, anyhow::Error> {
    let envs: BTreeSet<String> = services.iter().map(|s| parse_arg(s).1).collect();
    match envs.into_iter().collect::<Vec<_>>().as_slice() {
        [env] => Ok(env.clone()),
        envs => anyhow::bail!("services read together are in one environment, not {envs:?}"),
    }
}

/// Dev has its own ant-sawmill, prod's keeps every other environment's logs, see
/// ant-lumberjack's run.sh.
fn sawmill_url(env: &str) -> Result<String, anyhow::Error> {
    if env != "dev" {
        return prod_url("ant-sawmill");
    }
    let root = GitState::new().context("failed to find git root")?.root;
    let manifest = AnthillManifest::from_file(&root.join("projects/ant-sawmill/anthill.json"))
        .context("no anthill.json for ant-sawmill")?;
    let port = manifest
        .ports
        .and_then(|p| p.primary)
        .context("ant-sawmill has no primary port")?;
    Ok(format!("http://localhost:{port}"))
}

/// The stream selector for the services' lines, narrowed by host and level.
fn selector(services: &[String], cmd: &LogsCmd) -> Result<String, anyhow::Error> {
    let env = env(services)?;
    let apps: Vec<String> = services.iter().map(|s| parse_arg(s).0).collect();
    let mut labels = vec![
        match apps.as_slice() {
            [app] => format!("app={app:?}"),
            apps => format!("app=~{:?}", apps.join("|")),
        },
        format!("role={env:?}"),
    ];
    if let Some(host) = &cmd.host {
        labels.push(format!("host={host:?}"));
    }
    if let Some(level) = &cmd.level {
        labels.push(format!("level={level:?}"));
    }
    Ok(format!("{{{}}}", labels.join(", ")))
}

/// The LogQL reading the selector's lines, filtered and piped.
fn logql(selector: &str, cmd: &LogsCmd) -> String {
    let mut query = selector.to_string();
    if let Some(grep) = &cmd.grep {
        query.push_str(&format!(" |~ {grep:?}"));
    }
    if let Some(exclude) = &cmd.exclude {
        query.push_str(&format!(" !~ {exclude:?}"));
    }
    if let Some(pipeline) = &cmd.pipeline {
        query.push_str(&format!(" {pipeline}"));
    }
    query
}

/// The LogQL counting `logql`'s lines each step, per value of `by`'s labels.
fn stats(logql: &str, by: Option<&str>, step: TimeDelta) -> String {
    let count = format!("count_over_time({logql} [{}s])", step.num_seconds());
    match by {
        Some(by) => format!("sum by ({by}) ({count})"),
        None => format!("sum({count})"),
    }
}

#[derive(Deserialize)]
struct QueryResponse<T> {
    data: T,
}

#[derive(Deserialize)]
struct Streams {
    result: Vec<Stream>,
}

#[derive(Deserialize)]
struct Stream {
    stream: std::collections::HashMap<String, String>,
    /// (timestamp in nanoseconds, line) pairs.
    values: Vec<(String, String)>,
}

/// Every stream's lines, oldest first, each after its host, and its service when `with_app`.
fn render(streams: Streams, with_app: bool) -> Vec<String> {
    let mut lines: Vec<(u128, String)> = streams
        .result
        .into_iter()
        .flat_map(|stream| {
            let mut source = stream.stream.get("host").cloned().unwrap_or_default();
            if with_app {
                source.push(' ');
                source.push_str(
                    stream
                        .stream
                        .get("app")
                        .map(String::as_str)
                        .unwrap_or_default(),
                );
            }
            stream.values.into_iter().map(move |(timestamp, line)| {
                (
                    timestamp.parse().unwrap_or_default(),
                    format!("{source} {line}"),
                )
            })
        })
        .collect();
    lines.sort_by_key(|(timestamp, _)| *timestamp);
    lines.into_iter().map(|(_, line)| line).collect()
}

#[cfg(test)]
mod test {
    use chrono::TimeDelta;
    use clap::Parser;

    use super::{env, logql, parse_arg, render, selector, stats, LogsCmd, Streams};

    #[derive(clap::Parser)]
    struct Cli {
        #[command(flatten)]
        cmd: LogsCmd,
    }

    fn cmd(args: &[&str]) -> LogsCmd {
        Cli::parse_from([&["ah"], args].concat()).cmd
    }

    fn query(args: &[&str]) -> String {
        let cmd = cmd(args);
        logql(&selector(&cmd.services, &cmd).unwrap(), &cmd)
    }

    #[test]
    fn parse_arg_defaults_to_prod() {
        assert_eq!(
            parse_arg("ant-archive"),
            ("ant-archive".to_string(), "prod".to_string())
        );
        assert_eq!(
            parse_arg("ant-archive:beta"),
            ("ant-archive".to_string(), "beta".to_string())
        );
    }

    #[test]
    fn logql_selects_the_service_in_its_environment() {
        assert_eq!(
            query(&["ant-archive:beta"]),
            r#"{app="ant-archive", role="beta"}"#
        );
    }

    /// A request read across the gateway, the site and its API, in the order it happened.
    #[test]
    fn logql_selects_several_services_together() {
        assert_eq!(
            query(&["ant-gateway", "ant-looking-pretty", "ant-on-the-web"]),
            r#"{app=~"ant-gateway|ant-looking-pretty|ant-on-the-web", role="prod"}"#
        );
    }

    #[test]
    fn env_is_one_for_every_service() {
        assert_eq!(
            env(&["ant-gateway".to_string(), "ant-archive:prod".to_string()]).unwrap(),
            "prod"
        );
        assert!(env(&["ant-gateway:beta".to_string(), "ant-archive".to_string()]).is_err());
    }

    #[test]
    fn logql_narrows_by_host_level_and_regex() {
        assert_eq!(
            query(&[
                "ant-archive:prod",
                "--host",
                "antworker004",
                "--level",
                "error",
                "--grep",
                r#"ANT-ERR-\d+ "quoted""#,
            ]),
            r#"{app="ant-archive", role="prod", host="antworker004", level="error"} |~ "ANT-ERR-\\d+ \"quoted\"""#
        );
    }

    #[test]
    fn logql_excludes_then_pipes() {
        assert_eq!(
            query(&[
                "ant-gateway",
                "--grep",
                "typesofants",
                "--exclude",
                "ant-monitor",
                "--pipeline",
                r#"| json | status="499""#
            ]),
            r#"{app="ant-gateway", role="prod"} |~ "typesofants" !~ "ant-monitor" | json | status="499""#
        );
    }

    #[test]
    fn stats_counts_lines_each_step() {
        assert_eq!(
            stats(r#"{app="ant-gateway"}"#, None, TimeDelta::minutes(1)),
            r#"sum(count_over_time({app="ant-gateway"} [60s]))"#
        );
    }

    #[test]
    fn stats_counts_per_label() {
        assert_eq!(
            stats(
                r#"{app="ant-gateway"} | json"#,
                Some("status,host"),
                TimeDelta::seconds(30)
            ),
            r#"sum by (status,host) (count_over_time({app="ant-gateway"} | json [30s]))"#
        );
    }

    /// Lines read across services say which wrote them.
    #[test]
    fn render_names_the_service_when_reading_several() {
        let streams: Streams = serde_json::from_value(serde_json::json!({
            "result": [
                { "stream": { "app": "ant-gateway", "host": "antworker001" }, "values": [["100", "GET /"]] },
                { "stream": { "app": "ant-looking-pretty", "host": "antworker001" }, "values": [["200", "rendering /"]] }
            ]
        }))
        .unwrap();

        assert_eq!(
            render(streams, true),
            vec![
                "antworker001 ant-gateway GET /",
                "antworker001 ant-looking-pretty rendering /"
            ]
        );
    }

    /// Loki returns a stream per label set, newest first: the lines read in the order they were
    /// written, across hosts and levels.
    #[test]
    fn render_interleaves_streams_oldest_first() {
        let streams: Streams = serde_json::from_value(serde_json::json!({
            "result": [
                {
                    "stream": { "app": "ant-archive", "host": "antworker004", "level": "info" },
                    "values": [["300", "third"], ["100", "first"]]
                },
                {
                    "stream": { "app": "ant-archive", "host": "antworker005", "level": "error" },
                    "values": [["200", "second"]]
                }
            ]
        }))
        .unwrap();

        assert_eq!(
            render(streams, false),
            vec![
                "antworker004 first",
                "antworker005 second",
                "antworker004 third"
            ]
        );
    }
}
