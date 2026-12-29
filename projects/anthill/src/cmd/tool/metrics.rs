use std::collections::{BTreeMap, BTreeSet};

use anyhow::Context;
use chrono::{TimeDelta, Utc};
use serde::de::DeserializeOwned;
use serde::Deserialize;

use super::{prod_client, prod_url};
use super::series::{self, Steps};
use super::window::Window;

/// Metrics from ant-monitor (Prometheus), every environment's, told apart by their role label.
#[derive(clap::Args)]
pub struct MetricsCmd {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// A PromQL query's values now, at --to, or over --since or --from/--to.
    ///
    /// Examples:
    ///   ah tool metrics query 'probe_success == 0' --since 1d --changes
    ///   ah tool metrics query 'ALERTS' --since 1d --changes
    ///   ah tool metrics query 'increase(alertmanager_notifications_total[10m]) > 0' --since 1d
    Query {
        promql: String,
        #[command(flatten)]
        window: Window,
        #[command(flatten)]
        steps: Steps,
    },
    /// The metrics' names, those matching a regex when given, e.g. "probe_|ant_gateway".
    Names { regex: Option<String> },
    /// Each label the series matching a selector have, with its values, e.g. "probe_success" or
    /// '{job="ant-gateway-config"}'. Series seen in the last hour, or --since or --from/--to.
    Labels {
        selector: String,
        #[command(flatten)]
        window: Window,
    },
}

pub async fn metrics(cmd: MetricsCmd) -> Result<(), anyhow::Error> {
    let prometheus = Prometheus::new().await?;
    let now = Utc::now();

    let lines = match cmd.action {
        Action::Query {
            promql,
            window,
            steps,
        } => match window.range(now, None)? {
            Some(range) => {
                let how = steps.render(&range)?;
                let answer = prometheus
                    .get(
                        "query_range",
                        &[
                            ("query", promql),
                            ("start", range.start.to_rfc3339()),
                            ("end", range.end.to_rfc3339()),
                            ("step", how.step.num_seconds().to_string()),
                        ],
                    )
                    .await?;
                series::render(answer, &how)
            }
            None => {
                let at = window.end(now)?;
                let answer = prometheus
                    .get("query", &[("query", promql), ("time", at.to_rfc3339())])
                    .await?;
                series::render(
                    answer,
                    &steps.render(&super::window::Range { start: at, end: at })?,
                )
            }
        },
        Action::Names { regex } => {
            let mut query = vec![];
            if let Some(regex) = regex {
                query.push(("match[]", format!("{{__name__=~{regex:?}}}")));
            }
            prometheus
                .get::<Vec<String>>("label/__name__/values", &query)
                .await?
        }
        Action::Labels { selector, window } => {
            let range = window
                .range(now, Some(TimeDelta::hours(1)))?
                .context("labels read a range")?;
            let series = prometheus
                .get(
                    "series",
                    &[
                        ("match[]", selector),
                        ("start", range.start.to_rfc3339()),
                        ("end", range.end.to_rfc3339()),
                    ],
                )
                .await?;
            label_values(series)
        }
    };

    if lines.is_empty() {
        eprintln!("Nothing matched.");
    }
    for line in lines {
        println!("{line}");
    }
    Ok(())
}

struct Prometheus {
    base: String,
    client: reqwest::Client,
}

#[derive(Deserialize)]
struct Response<T> {
    data: Option<T>,
    error: Option<String>,
}

impl Prometheus {
    /// Prod's ant-monitor, at its anthill.json domain.
    async fn new() -> Result<Self, anyhow::Error> {
        Ok(Self {
            base: prod_url("ant-monitor")?,
            client: prod_client().await?,
        })
    }

    async fn get<T: DeserializeOwned>(
        &self,
        api: &str,
        query: &[(&str, String)],
    ) -> Result<T, anyhow::Error> {
        let res = self
            .client
            .get(format!("{}/api/v1/{api}", self.base))
            .query(query)
            .send()
            .await
            .with_context(|| format!("ant-monitor at {} unreachable", self.base))?;
        let status = res.status();
        let body = res.text().await?;
        let response: Response<T> =
            serde_json::from_str(&body).with_context(|| format!("ant-monitor: {status} {body}"))?;
        match (response.data, response.error) {
            (Some(data), None) => Ok(data),
            (_, error) => anyhow::bail!("ant-monitor: {status} {}", error.unwrap_or(body)),
        }
    }
}

/// A line per label the series have, `label: value, value, ...`, values in order.
fn label_values(series: Vec<BTreeMap<String, String>>) -> Vec<String> {
    let mut labels: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (label, value) in series.into_iter().flatten() {
        labels.entry(label).or_default().insert(value);
    }
    labels
        .into_iter()
        .map(|(label, values)| {
            format!(
                "{label}: {}",
                values.into_iter().collect::<Vec<_>>().join(", ")
            )
        })
        .collect()
}

#[cfg(test)]
mod test {
    use std::collections::BTreeMap;

    use super::label_values;

    fn series(labels: &[(&str, &str)]) -> BTreeMap<String, String> {
        labels
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// What to filter or group by, without reading every series.
    #[test]
    fn label_values_gathers_each_labels_values_across_series() {
        assert_eq!(
            label_values(vec![
                series(&[
                    ("__name__", "probe_success"),
                    ("instance", "https://typesofants.org"),
                    ("job", "ant-just-checking-in")
                ]),
                series(&[
                    ("__name__", "probe_success"),
                    ("instance", "https://6krill.com"),
                    ("job", "ant-just-checking-in")
                ]),
            ]),
            vec![
                "__name__: probe_success",
                "instance: https://6krill.com, https://typesofants.org",
                "job: ant-just-checking-in",
            ]
        );
    }
}
