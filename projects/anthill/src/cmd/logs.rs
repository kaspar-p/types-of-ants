use anthill_manifest::AnthillManifest;
use anyhow::Context;
use clap_complete::engine::ArgValueCompleter;
use serde::Deserialize;

use crate::complete::complete_projects;
use crate::git::GitState;

#[derive(clap::Args)]
pub struct LogsCmd {
    /// Service whose logs to read, "service" or "service:env". Environment defaults to "prod".
    /// Examples:
    ///   ant-archive
    ///   ant-archive:prod
    #[arg(add = ArgValueCompleter::new(complete_projects))]
    service_env: String,

    /// How far back to look, like 30m, 6h or 2d.
    #[arg(long, default_value = "1h")]
    since: String,

    /// The most recent lines to print.
    #[arg(long, default_value_t = 100)]
    limit: usize,

    /// Only lines matching this regex, e.g. "ANT-ERR-146|vacuum".
    #[arg(long, short)]
    grep: Option<String>,

    /// Only this host's lines, e.g. antworker004.
    #[arg(long)]
    host: Option<String>,

    /// Only lines of this level: trace, debug, info, warn, error or unknown.
    #[arg(long)]
    level: Option<String>,
}

pub async fn logs(cmd: LogsCmd) -> Result<(), anyhow::Error> {
    let (service, env) = parse_arg(&cmd.service_env);
    let sawmill = sawmill_url(&env)?;
    let query = logql(&service, &env, &cmd);

    let res = reqwest::Client::new()
        .get(format!("{sawmill}/loki/api/v1/query_range"))
        .query(&[
            ("query", query.as_str()),
            ("since", cmd.since.as_str()),
            ("limit", &cmd.limit.to_string()),
            ("direction", "backward"),
        ])
        .send()
        .await
        .with_context(|| format!("ant-sawmill at {sawmill} unreachable"))?;
    if !res.status().is_success() {
        anyhow::bail!("{query}: {} {}", res.status(), res.text().await?);
    }

    let lines = render(res.json().await.context("ant-sawmill's answer")?);
    if lines.is_empty() {
        eprintln!("No lines for {query} in the last {}.", cmd.since);
    }
    for line in lines {
        println!("{line}");
    }
    Ok(())
}

/// Parses "service" or "service:env" into (service, env).
fn parse_arg(input: &str) -> (String, String) {
    match input.split_once(':') {
        Some((service, env)) => (service.to_string(), env.to_string()),
        None => (input.to_string(), "prod".to_string()),
    }
}

/// Dev has its own ant-sawmill, prod's keeps every other environment's logs, see
/// ant-lumberjack's run.sh.
fn sawmill_url(env: &str) -> Result<String, anyhow::Error> {
    let root = GitState::new().context("failed to find git root")?.root;
    let manifest = AnthillManifest::from_file(&root.join("projects/ant-sawmill/anthill.json"))
        .context("no anthill.json for ant-sawmill")?;
    if env == "dev" {
        let port = manifest
            .ports
            .and_then(|p| p.primary)
            .context("ant-sawmill has no primary port")?;
        return Ok(format!("http://localhost:{port}"));
    }
    let domain = manifest
        .routing
        .iter()
        .find_map(|route| route.domain_in("prod"))
        .context("ant-sawmill has no domain")?;
    Ok(format!("https://{domain}"))
}

/// The LogQL selecting `service`'s lines in `env`.
fn logql(service: &str, env: &str, cmd: &LogsCmd) -> String {
    let mut labels = vec![format!("app={service:?}"), format!("role={env:?}")];
    if let Some(host) = &cmd.host {
        labels.push(format!("host={host:?}"));
    }
    if let Some(level) = &cmd.level {
        labels.push(format!("level={level:?}"));
    }
    let mut query = format!("{{{}}}", labels.join(", "));
    if let Some(grep) = &cmd.grep {
        query.push_str(&format!(" |~ {grep:?}"));
    }
    query
}

#[derive(Deserialize)]
struct QueryRangeResponse {
    data: QueryRangeResult,
}

#[derive(Deserialize)]
struct QueryRangeResult {
    result: Vec<Stream>,
}

#[derive(Deserialize)]
struct Stream {
    stream: std::collections::HashMap<String, String>,
    /// (timestamp in nanoseconds, line) pairs.
    values: Vec<(String, String)>,
}

/// Every stream's lines, oldest first, each after its host.
fn render(response: QueryRangeResponse) -> Vec<String> {
    let mut lines: Vec<(u128, String)> = response
        .data
        .result
        .into_iter()
        .flat_map(|stream| {
            let host = stream.stream.get("host").cloned().unwrap_or_default();
            stream.values.into_iter().map(move |(timestamp, line)| {
                (
                    timestamp.parse().unwrap_or_default(),
                    format!("{host} {line}"),
                )
            })
        })
        .collect();
    lines.sort_by_key(|(timestamp, _)| *timestamp);
    lines.into_iter().map(|(_, line)| line).collect()
}

#[cfg(test)]
mod test {
    use clap::Parser;

    use super::{logql, parse_arg, render, LogsCmd, QueryRangeResponse};

    #[derive(clap::Parser)]
    struct Cli {
        #[command(flatten)]
        cmd: LogsCmd,
    }

    fn cmd(args: &[&str]) -> LogsCmd {
        Cli::parse_from([&["ah"], args].concat()).cmd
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
            logql("ant-archive", "prod", &cmd(&["ant-archive:prod"])),
            r#"{app="ant-archive", role="prod"}"#
        );
    }

    #[test]
    fn logql_narrows_by_host_level_and_regex() {
        let cmd = cmd(&[
            "ant-archive:prod",
            "--host",
            "antworker004",
            "--level",
            "error",
            "--grep",
            r#"ANT-ERR-\d+ "quoted""#,
        ]);

        assert_eq!(
            logql("ant-archive", "prod", &cmd),
            r#"{app="ant-archive", role="prod", host="antworker004", level="error"} |~ "ANT-ERR-\\d+ \"quoted\"""#
        );
    }

    /// Loki returns a stream per label set, newest first: the lines read in the order they were
    /// written, across hosts and levels.
    #[test]
    fn render_interleaves_streams_oldest_first() {
        let response: QueryRangeResponse = serde_json::from_value(serde_json::json!({
            "data": {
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
            }
        }))
        .unwrap();

        assert_eq!(
            render(response),
            vec![
                "antworker004 first",
                "antworker005 second",
                "antworker004 third"
            ]
        );
    }
}
