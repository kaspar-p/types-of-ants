use std::path::{Path, PathBuf};

use anyhow::Context;
use serde_json::Value;

use super::prod_url;
use crate::git::GitState;

/// Prod's Grafana, ant-monitor-fe: its dashboards, read and written through its API.
#[derive(clap::Args)]
pub struct AntMonitorCmd {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Every dashboard's uid, title and folder.
    List,
    /// A dashboard's JSON, as `write` takes it back: `ah tool ant-monitor read log/ant-archive > d.json`.
    Read {
        /// The dashboard's title or uid.
        dashboard: String,
    },
    /// Deletes a dashboard, by its title or uid. Grafana keeps no copy: `read` it first to keep
    /// one.
    Delete {
        /// The dashboard's title or uid.
        dashboard: String,
    },
    /// Creates or updates a dashboard from a file `read` wrote. Without a uid it's a new
    /// dashboard. Grafana refuses the write if the dashboard changed since the read. It stays in
    /// the folder it was read from.
    Write {
        file: PathBuf,
        /// Kept in the dashboard's version history.
        #[arg(long, short)]
        message: Option<String>,
        /// Saves it into this folder, by title, like beta, made when there's none.
        #[arg(long)]
        folder: Option<String>,
    },
}

pub async fn ant_monitor(cmd: AntMonitorCmd) -> Result<(), anyhow::Error> {
    let grafana = Grafana::new()?;

    match cmd.action {
        Action::List => {
            for dashboard in grafana.search().await?.as_array().into_iter().flatten() {
                println!(
                    "{}\t{}\t{}",
                    dashboard["uid"].as_str().unwrap_or_default(),
                    dashboard["title"].as_str().unwrap_or_default(),
                    dashboard["folderTitle"].as_str().unwrap_or("General")
                );
            }
        }
        Action::Read { dashboard } => {
            let uid = find_dashboard(&grafana.search().await?, &dashboard)
                .with_context(|| format!("no dashboard titled or identified {dashboard}"))?;
            let read = grafana
                .send(
                    grafana
                        .client
                        .get(grafana.url(&format!("/api/dashboards/uid/{uid}"))),
                )
                .await?;
            println!("{}", serde_json::to_string_pretty(&read)?);
        }
        Action::Delete { dashboard } => {
            let uid = find_dashboard(&grafana.search().await?, &dashboard)
                .with_context(|| format!("no dashboard titled or identified {dashboard}"))?;
            grafana
                .send(
                    grafana
                        .client
                        .delete(grafana.url(&format!("/api/dashboards/uid/{uid}"))),
                )
                .await?;
            println!("Deleted {dashboard} ({uid})");
        }
        Action::Write {
            file,
            message,
            folder,
        } => {
            let folder_uid = match folder {
                Some(title) => Some(grafana.folder(&title).await?),
                None => None,
            };
            let request = save_request(
                &read_json(&file)?,
                message.as_deref(),
                folder_uid.as_deref(),
            )?;
            let saved = grafana
                .send(
                    grafana
                        .client
                        .post(grafana.url("/api/dashboards/db"))
                        .json(&request),
                )
                .await?;
            println!(
                "Saved {} as version {}: {}",
                request["dashboard"]["title"].as_str().unwrap_or_default(),
                saved["version"],
                grafana.url(saved["url"].as_str().unwrap_or_default())
            );
        }
    }
    Ok(())
}

fn read_json(file: &Path) -> Result<Value, anyhow::Error> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    serde_json::from_str(&text).with_context(|| format!("{} isn't JSON", file.display()))
}

struct Grafana {
    base: String,
    token: String,
    client: reqwest::Client,
}

impl Grafana {
    /// Prod's ant-monitor-fe, at its anthill.json domain, as the agents' service account, whose
    /// token ant-zookeeper keeps with prod's secrets.
    fn new() -> Result<Self, anyhow::Error> {
        let root = GitState::new().context("failed to find git root")?.root;
        let projects = root.join("projects");
        let token_file = projects
            .join("ant-zookeeper/dev-fs/dev-fs/secrets-db/prod")
            .join("ant_monitor_fe_agentic_auth_token.secret");
        let token = std::fs::read_to_string(&token_file)
            .with_context(|| format!("no token at {}", token_file.display()))?
            .trim()
            .to_string();
        Ok(Self {
            base: prod_url("ant-monitor-fe")?,
            token,
            client: reqwest::Client::new(),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    async fn search(&self) -> Result<Value, anyhow::Error> {
        self.send(
            self.client
                .get(self.url("/api/search"))
                .query(&[("type", "dash-db")]),
        )
        .await
    }

    /// The uid of the folder titled `title`, made when there's none.
    async fn folder(&self, title: &str) -> Result<String, anyhow::Error> {
        let folders = self.send(self.client.get(self.url("/api/folders"))).await?;
        let found = folders
            .as_array()
            .into_iter()
            .flatten()
            .find(|f| f["title"] == title)
            .and_then(|f| f["uid"].as_str());
        if let Some(uid) = found {
            return Ok(uid.to_string());
        }
        let made = self
            .send(
                self.client
                    .post(self.url("/api/folders"))
                    .json(&serde_json::json!({ "title": title })),
            )
            .await?;
        made["uid"]
            .as_str()
            .map(str::to_string)
            .with_context(|| format!("made folder {title}, but Grafana gave no uid: {made}"))
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<Value, anyhow::Error> {
        let res = request
            .bearer_auth(&self.token)
            .send()
            .await
            .with_context(|| format!("ant-monitor-fe at {} unreachable", self.base))?;
        let status = res.status();
        let body = res.text().await?;
        if !status.is_success() {
            anyhow::bail!("ant-monitor-fe: {status} {body}");
        }
        serde_json::from_str(&body).context("ant-monitor-fe's answer isn't JSON")
    }
}

/// The uid of the dashboard titled or identified `name`, among Grafana's search results.
fn find_dashboard(search: &Value, name: &str) -> Option<String> {
    search
        .as_array()?
        .iter()
        .find(|d| d["title"] == name || d["uid"] == name)
        .and_then(|d| d["uid"].as_str())
        .map(str::to_string)
}

/// Grafana's save request for `file`, a dashboard as `read` printed it, with its meta, or bare.
/// It goes into `folder_uid`, or back into the folder it was read from: without one Grafana
/// saves it into General.
fn save_request(
    file: &Value,
    message: Option<&str>,
    folder_uid: Option<&str>,
) -> Result<Value, anyhow::Error> {
    let dashboard = file.get("dashboard").unwrap_or(file);
    anyhow::ensure!(
        dashboard["title"].is_string(),
        "a dashboard needs a title, not {dashboard}"
    );
    let mut request = serde_json::json!({
        "dashboard": dashboard,
        "overwrite": false,
        "message": message.unwrap_or_default(),
    });
    let read_from = file["meta"]["folderUid"]
        .as_str()
        .filter(|uid| !uid.is_empty());
    if let Some(uid) = folder_uid.or(read_from) {
        request["folderUid"] = Value::String(uid.to_string());
    }
    Ok(request)
}

#[cfg(test)]
mod test {
    use serde_json::json;

    use super::{find_dashboard, save_request};

    #[test]
    fn find_dashboard_by_title_or_uid() {
        let search = json!([
            { "uid": "adg4wdw", "title": "log/ant-archive" },
            { "uid": "ops", "title": "ops" }
        ]);

        assert_eq!(
            find_dashboard(&search, "log/ant-archive").as_deref(),
            Some("adg4wdw")
        );
        assert_eq!(
            find_dashboard(&search, "adg4wdw").as_deref(),
            Some("adg4wdw")
        );
        assert_eq!(find_dashboard(&search, "log/ant"), None);
    }

    /// The version stays, so Grafana refuses to overwrite a dashboard someone saved since the
    /// read.
    #[test]
    fn save_request_keeps_the_version_and_never_overwrites() {
        let read = json!({
            "meta": { "canSave": true },
            "dashboard": { "uid": "adg4wdw", "title": "log/ant-archive", "version": 2 }
        });

        assert_eq!(
            save_request(&read, Some("prod only"), None).unwrap(),
            json!({
                "dashboard": { "uid": "adg4wdw", "title": "log/ant-archive", "version": 2 },
                "overwrite": false,
                "message": "prod only"
            })
        );
    }

    #[test]
    fn save_request_takes_a_bare_dashboard() {
        let bare = json!({ "title": "log/beta/ant-gateway", "panels": [] });

        assert_eq!(
            save_request(&bare, None, None).unwrap(),
            json!({
                "dashboard": { "title": "log/beta/ant-gateway", "panels": [] },
                "overwrite": false,
                "message": ""
            })
        );
    }

    /// Grafana saves a dashboard into General unless told its folder: one read from a folder is
    /// written back there.
    #[test]
    fn save_request_keeps_the_folder_it_was_read_from() {
        let read = json!({
            "meta": { "folderUid": "beta-folder" },
            "dashboard": { "uid": "beae0da9", "title": "log/beta/ant-gateway", "version": 1 }
        });

        let request = save_request(&read, None, None).unwrap();

        assert_eq!(request["folderUid"], "beta-folder");
    }

    #[test]
    fn save_request_moves_a_dashboard_into_another_folder() {
        let read = json!({
            "meta": { "folderUid": "" },
            "dashboard": { "uid": "beae0da9", "title": "log/beta/ant-gateway", "version": 1 }
        });

        let request = save_request(&read, None, Some("beta-folder")).unwrap();

        assert_eq!(request["folderUid"], "beta-folder");
    }

    #[test]
    fn save_request_of_a_dashboard_in_general_names_no_folder() {
        let bare = json!({ "title": "ops", "panels": [] });

        let request = save_request(&bare, None, None).unwrap();

        assert!(request.get("folderUid").is_none(), "{request}");
    }

    #[test]
    fn save_request_needs_a_title() {
        assert!(save_request(&json!({ "panels": [] }), None, None).is_err());
    }
}
