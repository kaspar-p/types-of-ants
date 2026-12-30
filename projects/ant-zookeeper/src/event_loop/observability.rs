//! A project's anthill.json `observability`, put in Consul during its own deploy, where the
//! consumers render it into their config: ant-lumberjack the log metrics, ant-monitor the alerts
//! and the scrape jobs.

use std::collections::BTreeMap;

use ant_library::sd::Role;
use anthill_manifest::{AnthillCluster, AnthillManifest, AnthillObservability};
use anyhow::Context;
use serde_json::Value;
use tracing::info;

use crate::{
    event_loop::{
        migrate::{read_artifact_file, revision_artifact},
        replicate::artifact_manifest,
    },
    state::AntZookeeperState,
};

/// Every role's log metrics, `{role}/{project}` under it. ant-lumberjack's vector.yaml.ctmpl reads
/// them.
pub const LOG_METRICS_PREFIX: &str = "typesofants/observability/log_metrics";

/// Every project's alert rules, `prod/{project}` under it. ant-monitor's alerts.yaml.ctmpl reads
/// them.
pub const ALERTS_PREFIX: &str = "typesofants/observability/alerts";

/// Every project's scrape jobs, `prod/{project}` under it, as the project wrote them. ant-monitor's
/// prometheus.yml.ctmpl reads them.
pub const METRICS_SCRAPE_JOBS_PREFIX: &str = "typesofants/observability/metrics_scrape_jobs";

/// The project whose alerts are the platform-wide ones, named for what they're about, like
/// `host.down`, instead of after it.
const GENERIC_ALERTS: &str = "ant-monitor";

/// The transform every project's log metrics read from in ant-lumberjack, labeled with each line's
/// app, host and role. Each role's lines are `labeled_{role}`.
const LABELED: &str = "labeled";

/// ant-lumberjack serves the metrics of transforms named so.
const METRICS_TRANSFORM: &str = "metrics_";

/// `log_metrics`, a Vector config of `transforms:` reading from `labeled`, scoped to `role`: each
/// transform renamed for the role and reading only the role's logs, its metrics tagged with the
/// role. One `"name": {transform}` line each, a YAML mapping's entries ant-lumberjack's template
/// indents under its own `transforms:`.
pub(crate) fn scope_log_metrics(log_metrics: &str, role: &str) -> Result<String, anyhow::Error> {
    let config: BTreeMap<String, BTreeMap<String, Value>> =
        serde_norway::from_str(log_metrics).context("parse the log metrics")?;
    if let Some(other) = config.keys().find(|k| *k != "transforms") {
        anyhow::bail!("log metrics can only add transforms, not {other}");
    }
    let transforms = config.get("transforms").cloned().unwrap_or_default();
    let own: Vec<String> = transforms.keys().cloned().collect();

    let rename = |name: &str| match name.strip_prefix(METRICS_TRANSFORM) {
        Some(rest) => format!("{METRICS_TRANSFORM}{role}_{rest}"),
        None => format!("{role}_{name}"),
    };

    let mut scoped = String::new();
    for (name, mut transform) in transforms {
        if let Some(inputs) = transform.get_mut("inputs").and_then(Value::as_array_mut) {
            for input in inputs {
                let from = input.as_str().unwrap_or_default().to_string();
                *input = Value::String(if from == LABELED {
                    format!("{LABELED}_{role}")
                } else if own.contains(&from) {
                    rename(&from)
                } else {
                    anyhow::bail!("{name} reads {from}, log metrics only read {LABELED} and their own transforms");
                });
            }
        }

        if transform.get("type").and_then(Value::as_str) == Some("log_to_metric") {
            for metric in transform
                .get_mut("metrics")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                let tags = metric
                    .as_object_mut()
                    .with_context(|| format!("{name}'s metrics aren't objects"))?
                    .entry("tags")
                    .or_insert_with(|| Value::Object(Default::default()));
                tags.as_object_mut()
                    .with_context(|| format!("{name}'s tags aren't an object"))?
                    .insert("role".to_string(), Value::String(role.to_string()));
            }
        }

        scoped.push_str(&format!(
            "{}: {}\n",
            serde_json::to_string(&rename(&name))?,
            serde_json::to_string(&transform)?
        ));
    }
    Ok(scoped)
}

/// The role `project`'s services register with in `environment`, like ant-host-agent registers
/// them: global infrastructure serves every environment as "infra".
pub(crate) fn role(manifest: &AnthillManifest, environment: &str) -> Result<Role, anyhow::Error> {
    match manifest.cluster {
        AnthillCluster::GlobalInfrastructure => Ok(Role::Infra),
        AnthillCluster::IsolatedEnvironment => environment.parse(),
    }
}

/// A file of the revision's artifact, by its path in the project.
async fn artifact_file(
    state: &AntZookeeperState,
    revision: &str,
    project: &str,
    path: &str,
) -> Result<String, anyhow::Error> {
    let artifact = revision_artifact(state, revision, project).await?;
    let path = path.to_string();
    tokio::task::spawn_blocking(move || read_artifact_file(&artifact, &path)).await?
}

/// `alerts`, a Prometheus rules file, ready to share ant-monitor's one rules file: each group named
/// `{project}/{group}`, names having to be unique in a file, and each alert labeled with the
/// project. Alerts must be named `{project}.snake_case.nested`, like metrics after their service,
/// except ant-monitor's generic ones. One `- {group}` line each, a YAML sequence's entries ant-monitor's template places under
/// its own `groups:`.
pub(crate) fn scope_alerts(alerts: &str, project: &str) -> Result<String, anyhow::Error> {
    let config: BTreeMap<String, Vec<Value>> =
        serde_norway::from_str(alerts).context("parse the alerts")?;
    if let Some(other) = config.keys().find(|k| *k != "groups") {
        anyhow::bail!("alerts are rule groups, not {other}");
    }

    let mut scoped = String::new();
    for mut group in config.get("groups").cloned().unwrap_or_default() {
        let group_object = group.as_object_mut().context("a group isn't an object")?;
        let name = group_object
            .get("name")
            .and_then(Value::as_str)
            .context("a group has no name")?;
        let name = format!("{project}/{name}");
        group_object.insert("name".to_string(), Value::String(name.clone()));

        for rule in group_object
            .get_mut("rules")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(alert) = rule.get("alert").and_then(Value::as_str) {
                if project != GENERIC_ALERTS && !alert.starts_with(&format!("{project}.")) {
                    anyhow::bail!("alert {alert} isn't named {project}.snake_case.nested");
                }
            }
            let labels = rule
                .as_object_mut()
                .with_context(|| format!("{name}'s rules aren't objects"))?
                .entry("labels")
                .or_insert_with(|| Value::Object(Default::default()));
            labels
                .as_object_mut()
                .with_context(|| format!("{name}'s labels aren't an object"))?
                .insert("project".to_string(), Value::String(project.to_string()));
        }

        scoped.push_str(&format!("- {}\n", serde_json::to_string(&group)?));
    }
    Ok(scoped)
}

/// `jobs`, Prometheus scrape jobs, checked to share ant-monitor's one config: nothing but
/// `scrape_configs`, each job named `{project}` or `{project} <more>`, names having to be unique in
/// a config. Kept as written: ant-monitor's template fills in its Consul agent, `${CONSUL_ADDRESS}`.
pub(crate) fn scope_metrics_scrape_jobs(
    jobs: &str,
    project: &str,
) -> Result<String, anyhow::Error> {
    let config: BTreeMap<String, Vec<Value>> =
        serde_norway::from_str(jobs).context("parse the scrape jobs")?;
    if let Some(other) = config.keys().find(|k| *k != "scrape_configs") {
        anyhow::bail!("scrape jobs are scrape_configs, not {other}");
    }
    for job in config.get("scrape_configs").into_iter().flatten() {
        let name = job
            .get("job_name")
            .and_then(Value::as_str)
            .context("a scrape job has no job_name")?;
        if name != project && !name.starts_with(&format!("{project} ")) {
            anyhow::bail!("scrape job {name} isn't named {project} or \"{project} <more>\"");
        }
    }
    Ok(jobs.to_string())
}

/// One kind of a project's observability: which file anthill.json names, and how it's prepared
/// for the config every project shares.
struct Contribution {
    what: &'static str,
    file: fn(&AnthillObservability) -> Option<String>,
    scope: fn(&str, &Role, &str) -> Result<String, anyhow::Error>,
}

const LOG_METRICS: Contribution = Contribution {
    what: "log metrics",
    file: |o| o.log_metrics.clone(),
    scope: |content, role, _| scope_log_metrics(content, role.as_str()),
};

const ALERTS: Contribution = Contribution {
    what: "alerts",
    file: |o| o.alerts.clone(),
    scope: |content, _, project| scope_alerts(content, project),
};

const METRICS_SCRAPE_JOBS: Contribution = Contribution {
    what: "scrape jobs",
    file: |o| o.metrics_scrape_jobs.clone(),
    scope: |content, _, project| scope_metrics_scrape_jobs(content, project),
};

/// Puts `revision`'s file of `contribution` at `{prefix}/{role}/{project}` in Consul, or removes
/// the key when it declares none. `deployed` is the deployment's revision, whose manifest says the
/// role; `revision` the one whose file to apply, the previous one on unwind.
async fn push_step(
    state: &AntZookeeperState,
    contribution: Contribution,
    prefix: &str,
    deployed: &str,
    revision: Option<&str>,
    project: &str,
    environment: &str,
) -> Result<(), anyhow::Error> {
    let manifest = |revision: String| async move {
        let artifact = revision_artifact(state, &revision, project).await?;
        tokio::task::spawn_blocking(move || artifact_manifest(&artifact)).await?
    };
    let role = role(&manifest(deployed.to_string()).await?, environment)?;
    let key = format!("{prefix}/{role}/{project}");
    let what = contribution.what;
    // A project is its environment's or infra: a key under the other is from before it changed
    // role, and its consumers would read both.
    let other = match role {
        Role::Infra => environment,
        _ => Role::Infra.as_str(),
    };
    let stale = format!("{prefix}/{other}/{project}");
    if state.consul.get(&stale).await?.is_some() {
        info!("Removing {project}'s {what} at {stale}, from before it was {role}");
        state.consul.delete(&stale).await?;
    }

    let declared = match revision {
        Some(revision) => manifest(revision.to_string())
            .await?
            .observability
            .as_ref()
            .and_then(contribution.file)
            .map(|path| (revision, path)),
        None => None,
    };

    match declared {
        Some((revision, path)) => {
            let content = artifact_file(state, revision, project, &path).await?;
            let scoped = (contribution.scope)(&content, &role, project)
                .with_context(|| format!("{project}'s {path}"))?;
            info!("Putting {project}'s {what} for {role} at {key}");
            state.consul.put(&key, &scoped).await
        }
        None => {
            info!("Removing {project}'s {what} for {role} at {key}");
            state.consul.delete(&key).await
        }
    }
}

/// The observability_log_metrics step, see push_step.
pub async fn push_log_metrics_step(
    state: &AntZookeeperState,
    deployed: &str,
    revision: Option<&str>,
    project: &str,
    environment: &str,
) -> Result<(), anyhow::Error> {
    push_step(
        state,
        LOG_METRICS,
        LOG_METRICS_PREFIX,
        deployed,
        revision,
        project,
        environment,
    )
    .await
}

/// The observability_alerts step, see push_step. Prod only, the DAG has no step elsewhere.
pub async fn push_alerts_step(
    state: &AntZookeeperState,
    deployed: &str,
    revision: Option<&str>,
    project: &str,
    environment: &str,
) -> Result<(), anyhow::Error> {
    push_step(
        state,
        ALERTS,
        ALERTS_PREFIX,
        deployed,
        revision,
        project,
        environment,
    )
    .await
}

/// The observability_metrics_scrape_jobs step, see push_step. Prod only, the DAG has no step
/// elsewhere.
pub async fn push_metrics_scrape_jobs_step(
    state: &AntZookeeperState,
    deployed: &str,
    revision: Option<&str>,
    project: &str,
    environment: &str,
) -> Result<(), anyhow::Error> {
    push_step(
        state,
        METRICS_SCRAPE_JOBS,
        METRICS_SCRAPE_JOBS_PREFIX,
        deployed,
        revision,
        project,
        environment,
    )
    .await
}

#[cfg(test)]
mod test {
    use serde_json::{json, Value};

    use super::{scope_alerts, scope_log_metrics, scope_metrics_scrape_jobs};

    /// The transforms as ant-lumberjack's template places them, under its `transforms:`.
    fn rendered(scoped: &str) -> Value {
        let indented: String = scoped.lines().map(|l| format!("  {l}\n")).collect();
        let config: Value = serde_norway::from_str(&format!("transforms:\n{indented}")).unwrap();
        config["transforms"].clone()
    }

    const LOG_METRICS: &str = r#"
transforms:
  ant_gateway_requests:
    type: remap
    inputs: ["labeled"]
    source: |
      . = {"app": "{{ app }}"}
  metrics_ant_gateway:
    type: log_to_metric
    inputs: ["ant_gateway_requests"]
    metrics:
      - type: counter
        field: app
        name: http_requests_total
        tags: &labels
          app: "{{ app }}"
      - type: histogram
        field: app
        name: http_request_duration_seconds
        tags: *labels
      - type: counter
        field: app
        name: untagged_total
"#;

    /// Both environments' copies sit side by side in one Vector, so each reads its own role's logs
    /// under its own names, and its metrics say which role they're from.
    #[test]
    fn scope_log_metrics_reads_only_its_roles_logs() {
        let transforms = rendered(&scope_log_metrics(LOG_METRICS, "beta").unwrap());

        let names: Vec<&String> = transforms.as_object().unwrap().keys().collect();
        assert_eq!(
            names,
            vec!["beta_ant_gateway_requests", "metrics_beta_ant_gateway"]
        );
        assert_eq!(
            transforms["beta_ant_gateway_requests"]["inputs"],
            json!(["labeled_beta"])
        );
        assert_eq!(
            transforms["metrics_beta_ant_gateway"]["inputs"],
            json!(["beta_ant_gateway_requests"])
        );
        assert_eq!(
            transforms["beta_ant_gateway_requests"]["source"],
            json!(". = {\"app\": \"{{ app }}\"}\n")
        );
        for metric in transforms["metrics_beta_ant_gateway"]["metrics"]
            .as_array()
            .unwrap()
        {
            assert_eq!(metric["tags"]["role"], json!("beta"), "{metric}");
        }
        assert_eq!(
            transforms["metrics_beta_ant_gateway"]["metrics"][0]["tags"]["app"],
            json!("{{ app }}")
        );
    }

    /// A project's metrics come from its own logs, not another project's transforms or the raw
    /// sources, which aren't labeled with a role.
    #[test]
    fn scope_log_metrics_refuses_inputs_outside_the_file() {
        let log_metrics = "transforms:\n  mine:\n    type: filter\n    inputs: [\"logs_docker\"]\n    condition: \"true\"\n";

        let err = scope_log_metrics(log_metrics, "prod").unwrap_err();

        assert!(format!("{err:#}").contains("logs_docker"), "{err:#}");
    }

    /// Sources and sinks are ant-lumberjack's, a project only adds transforms.
    #[test]
    fn scope_log_metrics_refuses_anything_but_transforms() {
        let log_metrics = "sinks:\n  mine:\n    type: console\n    inputs: [\"labeled\"]\n";

        let err = scope_log_metrics(log_metrics, "prod").unwrap_err();

        assert!(format!("{err:#}").contains("sinks"), "{err:#}");
    }

    /// The rules as ant-monitor's template places them, under its `groups:`.
    fn rendered_groups(scoped: &str) -> Value {
        let config: Value = serde_norway::from_str(&format!("groups:\n{scoped}")).unwrap();
        config["groups"].clone()
    }

    const ALERTS: &str = r#"
groups:
  - name: requests
    rules:
      - alert: ant-on-the-web.http.errors
        expr: rate(ant_on_the_web_http_requests_total{status=~"5.."}[5m]) > 0
        labels:
          severity: critical
        annotations:
          summary: "{{ $labels.instance }} answers 5xx"
      - alert: ant-on-the-web.http.slow
        expr: ant_on_the_web_p95 > 1
"#;

    /// Every project's groups share one rules file, where group names must be unique, and its
    /// alerts say whose they are.
    #[test]
    fn scope_alerts_names_the_groups_and_alerts_after_the_project() {
        let groups = rendered_groups(&scope_alerts(ALERTS, "ant-on-the-web").unwrap());

        assert_eq!(groups.as_array().unwrap().len(), 1);
        assert_eq!(groups[0]["name"], json!("ant-on-the-web/requests"));
        let rules = groups[0]["rules"].as_array().unwrap();
        assert_eq!(
            rules[0]["labels"],
            json!({"severity": "critical", "project": "ant-on-the-web"})
        );
        assert_eq!(rules[1]["labels"], json!({"project": "ant-on-the-web"}));
        assert_eq!(
            rules[0]["annotations"]["summary"],
            json!("{{ $labels.instance }} answers 5xx")
        );
    }

    /// Alerts are named after their project, `{project}.snake_case.nested`, like metrics are, so a
    /// name says whose it is and two projects' can't collide.
    #[test]
    fn scope_alerts_refuses_alerts_not_named_after_the_project() {
        let alerts = "groups:\n  - name: g\n    rules:\n      - alert: ant-gateway.down\n        expr: up == 0\n";

        let err = scope_alerts(alerts, "ant-on-the-web").unwrap_err();

        assert!(format!("{err:#}").contains("ant-gateway.down"), "{err:#}");
    }

    /// ant-monitor's alerts are the platform-wide ones, named for what they're about, e.g.
    /// `host.down`.
    #[test]
    fn scope_alerts_takes_ant_monitors_alerts_as_named() {
        let alerts =
            "groups:\n  - name: g\n    rules:\n      - alert: host.down\n        expr: up == 0\n";

        let groups = rendered_groups(&scope_alerts(alerts, "ant-monitor").unwrap());

        assert_eq!(groups[0]["rules"][0]["alert"], json!("host.down"));
    }

    /// A rules file is groups, anything else isn't Prometheus'.
    #[test]
    fn scope_alerts_refuses_anything_but_groups() {
        let err = scope_alerts(
            "rules:\n  - alert: A\n    expr: up == 0\n",
            "ant-on-the-web",
        )
        .unwrap_err();

        assert!(format!("{err:#}").contains("rules"), "{err:#}");
    }

    /// Jobs are named after their project, `{project}` or `{project} <more>`, so two projects'
    /// can't collide: Prometheus refuses a config naming a job twice.
    #[test]
    fn scope_metrics_scrape_jobs_refuses_jobs_not_named_after_the_project() {
        let jobs = "scrape_configs:\n  - job_name: ant-just-checking-in-probes\n";

        let err = scope_metrics_scrape_jobs(jobs, "ant-just-checking-in").unwrap_err();

        assert!(
            format!("{err:#}").contains("ant-just-checking-in-probes"),
            "{err:#}"
        );
    }

    /// The rest of Prometheus's config is ant-monitor's, a project only adds scrape jobs.
    #[test]
    fn scope_metrics_scrape_jobs_refuses_anything_but_scrape_configs() {
        let err = scope_metrics_scrape_jobs(
            "remote_write:\n  - url: http://elsewhere\n",
            "ant-just-checking-in",
        )
        .unwrap_err();

        assert!(format!("{err:#}").contains("remote_write"), "{err:#}");
    }
}
