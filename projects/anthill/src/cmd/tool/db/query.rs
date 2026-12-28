//! One SQL query against ant-data-silo, every database's mirror and changelog, read-only: each
//! source's tables are `<source>.<table>`, like ant_data_farm.registered_user, and every change to
//! them `<source>_changes.<table>`, see docs/design/2026-12-24-data-silo.md. Asks the silo's hand,
//! with ah's token from the environment's secrets.

use ant_base_db::query::Answer;
use ant_library::secret::format::Text;
use ant_library::services::{host_address, Services};
use ant_zookeeper::{event_loop::analytics::SILO_PROJECT, secrets::SecretId};
use anthill_manifest::AnthillManifest;
use anyhow::Context;
use serde_json::{Map, Value};

use super::super::zookeeper_secrets;
use crate::git::GitState;

/// Ask ant-data-silo one read-only SQL query, like
/// `select count(*) from ant_data_farm.registered_user`, and print its answer.
#[derive(clap::Args)]
pub struct QueryCmd {
    /// The query. Several statements print the last one's answer.
    sql: String,

    #[command(flatten)]
    silo: SiloArgs,
}

/// Which silo to ask, and how to print its answer.
#[derive(clap::Args)]
pub(crate) struct SiloArgs {
    /// The environment whose silo to ask.
    #[arg(long, default_value = "prod")]
    env: String,

    /// table to read, csv or json to pipe.
    #[arg(long, value_enum, default_value_t = Format::Table)]
    format: Format,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum Format {
    Table,
    Csv,
    Json,
}

/// ah's token for database hands, whose hash is ah's line in ant_db_hand_clients.
const TOKEN_SECRET: &str = "ant_db_hand_ah_token";

pub async fn query(cmd: QueryCmd) -> Result<(), anyhow::Error> {
    print(&cmd.silo, &cmd.sql).await
}

/// Ask `silo` `sql` and print its answer.
pub(crate) async fn print(silo: &SiloArgs, sql: &str) -> Result<(), anyhow::Error> {
    let hand = silo_hand(&silo.env)?;
    let token = {
        zookeeper_secrets()?
            .load(SecretId {
                environment: &silo.env,
                name: TOKEN_SECRET,
                host: None,
            })?
            .parse::<Text>()?
            .0
    };

    let answer = ask(&hand, &token, sql).await?;
    for line in render(&answer, silo.format)? {
        println!("{line}");
    }
    Ok(())
}

/// The environment's silo's hand, at the host services.json runs it on and its anthill.json's
/// hand port.
fn silo_hand(env: &str) -> Result<String, anyhow::Error> {
    let root = GitState::new().context("failed to find git root")?.root;
    let services = Services::from_path(&root.join("services.json"))?;
    let host = services
        .list_hosts_with_project(SILO_PROJECT)
        .into_iter()
        .find(|(_, instance)| instance.env.to_string() == env)
        .map(|(host, _)| host.to_string())
        .with_context(|| format!("services.json runs no {SILO_PROJECT} in {env}"))?;
    let manifest = AnthillManifest::from_file(
        &root
            .join("projects")
            .join(SILO_PROJECT)
            .join("anthill.json"),
    )?;
    let port = manifest
        .ports
        .as_ref()
        .and_then(|p| p.hand)
        .with_context(|| format!("{SILO_PROJECT} has no hand port"))?;
    Ok(format!("http://{}:{port}", host_address(&host)))
}

/// The hand at `hand`'s answer to `sql`, or what it says is wrong with it.
pub async fn ask(hand: &str, token: &str, sql: &str) -> Result<Answer, anyhow::Error> {
    let res = reqwest::Client::new()
        .post(format!("{hand}/query"))
        .bearer_auth(token)
        .json(&serde_json::json!({ "sql": sql }))
        .send()
        .await
        .with_context(|| format!("asking {hand}"))?;
    let status = res.status();
    if status.is_success() {
        return Ok(res.json().await?);
    }
    let body: Value = res.json().await.unwrap_or(Value::Null);
    match body.get("error").and_then(Value::as_str) {
        Some(error) => anyhow::bail!("{error}"),
        None => anyhow::bail!("{hand} answered {status}"),
    }
}

fn render(answer: &Answer, format: Format) -> Result<Vec<String>, anyhow::Error> {
    Ok(match format {
        Format::Table => table(answer),
        Format::Csv => answer
            .rows
            .iter()
            .map(|row| row.iter().map(|v| v.as_deref()).collect::<Vec<_>>())
            .fold(
                vec![csv_line(answer.columns.iter().map(|c| Some(c.as_str())))],
                |mut lines, row| {
                    lines.push(csv_line(row.into_iter()));
                    lines
                },
            ),
        Format::Json => answer
            .rows
            .iter()
            .map(|row| {
                let object: Map<String, Value> = answer
                    .columns
                    .iter()
                    .cloned()
                    .zip(
                        row.iter()
                            .map(|v| v.clone().map_or(Value::Null, Value::String)),
                    )
                    .collect();
                serde_json::to_string(&object)
            })
            .collect::<Result<_, _>>()?,
    })
}

/// The answer as psql prints it: a header, a rule, a row per line, null as nothing, and the count.
fn table(answer: &Answer) -> Vec<String> {
    let mut widths: Vec<usize> = answer.columns.iter().map(|c| c.chars().count()).collect();
    for row in &answer.rows {
        for (width, value) in widths.iter_mut().zip(row) {
            *width = (*width).max(value.as_deref().unwrap_or("").chars().count());
        }
    }
    let line = |values: Vec<&str>| {
        values
            .iter()
            .zip(&widths)
            .map(|(value, width)| format!(" {value:<width$} "))
            .collect::<Vec<_>>()
            .join("|")
            .trim_end()
            .to_string()
    };

    let mut lines = vec![
        line(answer.columns.iter().map(String::as_str).collect()),
        widths
            .iter()
            .map(|w| "-".repeat(w + 2))
            .collect::<Vec<_>>()
            .join("+"),
    ];
    for row in &answer.rows {
        lines.push(line(
            row.iter().map(|v| v.as_deref().unwrap_or("")).collect(),
        ));
    }
    lines.push(match answer.rows.len() {
        1 => "(1 row)".to_string(),
        n => format!("({n} rows)"),
    });
    lines
}

/// One CSV line: a value with a comma, quote or line break quoted, null as nothing.
fn csv_line<'a>(values: impl Iterator<Item = Option<&'a str>>) -> String {
    values
        .map(|value| match value {
            Some(v) if v.contains([',', '"', '\n', '\r']) => {
                format!("\"{}\"", v.replace('"', "\"\""))
            }
            Some(v) => v.to_string(),
            None => String::new(),
        })
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
pub(crate) mod test {
    use std::{path::PathBuf, sync::Arc};

    use ant_base_db::{
        make_routes,
        metrics::Metrics,
        query::{Answer, QueryRole},
        state::{Database, Hand},
    };
    use ant_library::secret::format::{Lines, UserHash, MAIN};
    use ant_library_test::{axum_test_client::TestClient, db::TestDatabase};
    use ant_zookeeper::event_loop::migrate::{apply_one, apply_pending, MigrationTarget};

    use super::{ask, render, Format};

    /// ant-data-silo's hand, on a database with the silo's own migrations and one table its
    /// query role may read, and its changelog, like a source's after a sync.
    pub(crate) async fn silo_hand() -> (TestDatabase, TestClient) {
        let db = TestDatabase::new("ant-data-silo").await;
        let target = MigrationTarget {
            host: db.config.host.clone(),
            port: db.config.port,
            database: db.config.database_name.clone(),
            user: db.config.database_user.clone(),
            password: db.config.database_password.clone(),
            monitoring_password: Some("monitoring".to_string()),
            tls: None,
        };
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        apply_pending(&target, &root.join("ant-data-silo/migrations"))
            .await
            .unwrap();
        let grant = tempfile::NamedTempFile::with_suffix(".sql").unwrap();
        std::fs::write(
            grant.path(),
            "create schema ant_data_farm;
             create table ant_data_farm.ant (ant_id int primary key, content text);
             insert into ant_data_farm.ant values (1, 'ant who asks');
             create schema ant_data_farm_changes;
             create table ant_data_farm_changes.ant (_seq bigint, ant_id int);
             grant usage on schema ant_data_farm, ant_data_farm_changes to ant_data_silo_query;
             grant select on all tables in schema ant_data_farm, ant_data_farm_changes
               to ant_data_silo_query;",
        )
        .unwrap();
        apply_one(&target, grant.path()).await.unwrap();

        let hand = Hand {
            database: Arc::new(Database {
                host: target.host,
                port: target.port,
                name: target.database,
                user: target.user,
                password: target.password,
            }),
            clients: Arc::new(Lines(vec![UserHash::new(
                "ah",
                "ah-token",
                vec![MAIN.to_string()],
            )])),
            pg_dump: db.binary_dir().join("pg_dump"),
            metrics: Metrics::register(&mut ant_library::metrics::Registry::default()),
            query: Some(Arc::new(QueryRole::new("ant_data_silo_query"))),
        };
        let client = TestClient::new(make_routes(hand)).await;
        (db, client)
    }

    #[tokio::test]
    async fn ask_answers_as_the_silos_query_role() {
        let (_db, hand) = silo_hand().await;

        let answer = ask(
            &hand.base_url(),
            "ah-token",
            "select * from ant_data_farm.ant",
        )
        .await
        .unwrap();

        assert_eq!(
            answer,
            Answer {
                columns: vec!["ant_id".to_string(), "content".to_string()],
                rows: vec![vec![
                    Some("1".to_string()),
                    Some("ant who asks".to_string())
                ]],
            }
        );
    }

    /// Postgres's reason, not just a status, so the query can be fixed.
    #[tokio::test]
    async fn ask_says_why_a_query_was_refused() {
        let (_db, hand) = silo_hand().await;

        let error = ask(
            &hand.base_url(),
            "ah-token",
            "delete from ant_data_farm.ant",
        )
        .await
        .unwrap_err();

        assert!(format!("{error}").contains("read-only"), "{error}");
    }

    fn answer() -> Answer {
        Answer {
            columns: vec!["ant_id".to_string(), "suggestion".to_string()],
            rows: vec![
                vec![Some("1".to_string()), Some("ants, \"quoted\"".to_string())],
                vec![Some("22".to_string()), None],
            ],
        }
    }

    #[test]
    fn table_lines_up_columns_like_psql() {
        assert_eq!(
            render(&answer(), Format::Table).unwrap(),
            vec![
                " ant_id | suggestion",
                "--------+----------------",
                " 1      | ants, \"quoted\"",
                " 22     |",
                "(2 rows)",
            ]
        );
    }

    #[test]
    fn csv_quotes_what_needs_it_and_leaves_null_empty() {
        assert_eq!(
            render(&answer(), Format::Csv).unwrap(),
            vec!["ant_id,suggestion", "1,\"ants, \"\"quoted\"\"\"", "22,"]
        );
    }

    #[test]
    fn json_is_an_object_per_row() {
        assert_eq!(
            render(&answer(), Format::Json).unwrap(),
            vec![
                r#"{"ant_id":"1","suggestion":"ants, \"quoted\""}"#,
                r#"{"ant_id":"22","suggestion":null}"#,
            ]
        );
    }
}
