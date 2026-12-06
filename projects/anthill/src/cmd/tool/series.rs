//! Prometheus' and Loki's query answers, the same shape from both: series of samples, rendered a
//! series at a time.

use std::collections::BTreeMap;

use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;

use super::window::{duration, format, Range};

/// The `data` of a query answer: a moment's values, or each series' samples over a range.
#[derive(Deserialize)]
#[serde(tag = "resultType", content = "result", rename_all = "lowercase")]
pub enum Answer {
    Vector(Vec<Instant>),
    Matrix(Vec<Series>),
    Scalar(Sample),
}

#[derive(Deserialize)]
pub struct Instant {
    metric: BTreeMap<String, String>,
    value: Sample,
}

#[derive(Deserialize)]
pub struct Series {
    metric: BTreeMap<String, String>,
    values: Vec<Sample>,
}

/// (seconds since the epoch, value).
#[derive(Deserialize)]
pub struct Sample(f64, String);

/// How samples over a range print.
pub struct Render {
    /// The query's step, so a missing sample shows as a gap.
    pub step: TimeDelta,
    /// Only the samples whose value differs from the one before, for a long range that's mostly
    /// the same.
    pub changes: bool,
}

/// How a range is stepped through and printed.
#[derive(clap::Args)]
pub struct Steps {
    /// The length of a step across the range, like 15s or 1m. Defaults to a round length giving
    /// about a hundred and twenty steps.
    #[arg(long)]
    step: Option<String>,

    /// Only the samples whose value differs from the one before.
    #[arg(long)]
    changes: bool,
}

impl Steps {
    pub fn render(&self, range: &Range) -> Result<Render, anyhow::Error> {
        Ok(Render {
            step: match &self.step {
                Some(step) => duration(step)?,
                None => range.step(),
            },
            changes: self.changes,
        })
    }
}

/// The answer's lines, a series' samples indented under it, series in label order.
pub fn render(answer: Answer, how: &Render) -> Vec<String> {
    match answer {
        Answer::Scalar(Sample(_, scalar)) => vec![value(&scalar)],
        Answer::Vector(instants) => {
            let mut lines: Vec<String> = instants
                .iter()
                .map(|instant| format!("{} {}", labels(&instant.metric), value(&instant.value.1)))
                .collect();
            lines.sort();
            lines
        }
        Answer::Matrix(mut series) => {
            series.sort_by_key(|series| labels(&series.metric));
            series
                .iter()
                .flat_map(|series| {
                    std::iter::once(labels(&series.metric)).chain(samples(&series.values, how))
                })
                .collect()
        }
    }
}

/// A series' samples, a step without one shown as "-".
fn samples(values: &[Sample], how: &Render) -> Vec<String> {
    let at = |seconds: f64| DateTime::<Utc>::from_timestamp(seconds as i64, 0).unwrap_or_default();
    let mut lines = vec![];
    let mut previous: Option<(DateTime<Utc>, String)> = None;
    for Sample(seconds, sample) in values {
        let time = at(*seconds);
        let sample = value(sample);
        if let Some((before, _)) = &previous {
            if time - *before > how.step {
                lines.push(format!("  {} -", format(*before + how.step)));
                previous = None;
            }
        }
        let changed = previous
            .as_ref()
            .is_none_or(|(_, before)| *before != sample);
        if !how.changes || changed {
            lines.push(format!("  {} {sample}", format(time)));
        }
        previous = Some((time, sample));
    }
    lines
}

/// `name{label="value", ...}`, labels in order.
fn labels(metric: &BTreeMap<String, String>) -> String {
    let name = metric
        .get("__name__")
        .map(String::as_str)
        .unwrap_or_default();
    let labels: Vec<String> = metric
        .iter()
        .filter(|(label, _)| *label != "__name__")
        .map(|(label, value)| format!("{label}={value:?}"))
        .collect();
    format!("{name}{{{}}}", labels.join(", "))
}

/// A value without float noise: at most four decimals, no trailing zeros.
fn value(value: &str) -> String {
    match value.parse::<f64>() {
        Ok(number) if number.is_finite() => {
            let rounded = format!("{number:.4}");
            rounded
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string()
        }
        _ => value.to_string(),
    }
}

#[cfg(test)]
mod test {
    use chrono::TimeDelta;
    use serde_json::json;

    use super::{render, Answer, Render};

    fn answer(data: serde_json::Value) -> Answer {
        serde_json::from_value(data).unwrap()
    }

    const STEP: Render = Render {
        step: TimeDelta::seconds(30),
        changes: false,
    };

    #[test]
    fn render_a_moment_as_a_line_per_series() {
        let answer = answer(json!({
            "resultType": "vector",
            "result": [
                { "metric": { "__name__": "up", "job": "b", "instance": "antworker004" }, "value": [1796517101.4, "0"] },
                { "metric": { "__name__": "up", "job": "a" }, "value": [1796517101.4, "1"] }
            ]
        }));

        assert_eq!(
            render(answer, &STEP),
            vec![
                r#"up{instance="antworker004", job="b"} 0"#,
                r#"up{job="a"} 1"#
            ]
        );
    }

    #[test]
    fn render_a_range_under_each_series_with_its_gaps() {
        let answer = answer(json!({
            "resultType": "matrix",
            "result": [{
                "metric": { "instance": "https://www.typesofants.org" },
                "values": [
                    [1796513190, "1"],
                    [1796513220, "0.33333333"],
                    [1796513310, "1"]
                ]
            }]
        }));

        assert_eq!(
            render(answer, &STEP),
            vec![
                r#"{instance="https://www.typesofants.org"}"#,
                "  2026-12-05 23:26:30 1",
                "  2026-12-05 23:27:00 0.3333",
                "  2026-12-05 23:27:30 -",
                "  2026-12-05 23:28:30 1",
            ]
        );
    }

    /// A day of a probe is a few lines: where it failed, and where it came back.
    #[test]
    fn render_only_changes() {
        let answer = answer(json!({
            "resultType": "matrix",
            "result": [{
                "metric": {},
                "values": [
                    [1796513190, "1"],
                    [1796513220, "1"],
                    [1796513250, "0"],
                    [1796513280, "1"],
                    [1796513310, "1"]
                ]
            }]
        }));

        assert_eq!(
            render(
                answer,
                &Render {
                    changes: true,
                    ..STEP
                }
            ),
            vec![
                "{}",
                "  2026-12-05 23:26:30 1",
                "  2026-12-05 23:27:30 0",
                "  2026-12-05 23:28:00 1",
            ]
        );
    }

    #[test]
    fn render_a_scalar_as_its_value() {
        let answer = answer(json!({ "resultType": "scalar", "result": [1796517101.4, "4.50000"] }));

        assert_eq!(render(answer, &STEP), vec!["4.5"]);
    }
}
