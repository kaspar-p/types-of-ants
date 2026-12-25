//! /query: one SQL query, read-only, for `ah tool db query`. Only a hand given a query role answers it,
//! ant-data-silo's, and it runs the query logged in as that role, which may only read: a query
//! never runs as the database's owner.

use std::time::Duration;

use axum::Json;
use futures::StreamExt;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tokio_postgres::{NoTls, SimpleQueryMessage};
use tracing::warn;

use crate::state::Database;

/// The most rows an answer has. A bigger one is refused instead of filling the hand's memory, a
/// query can count or aggregate instead.
const ROW_LIMIT: usize = 100_000;

/// How long a query may run, set for its connection.
const STATEMENT_TIMEOUT: Duration = Duration::from_secs(60);

/// The role /query logs in as.
#[derive(Debug)]
pub struct QueryRole {
    role: String,
    /// Held while the role's password is set and used to log in, so two queries don't each set
    /// one and log in with the other's.
    login: Mutex<()>,
}

impl QueryRole {
    pub fn new(role: &str) -> Self {
        Self {
            role: role.to_string(),
            login: Mutex::new(()),
        }
    }

    /// A connection as the role. Its password is made for each login, set by the database's
    /// owner, so it's never stored anywhere and only the hand ever knows it.
    async fn connect(&self, database: &Database) -> Result<tokio_postgres::Client, anyhow::Error> {
        let _login = self.login.lock().await;
        let password = password();
        let (owner, connection) = database
            .config(&database.user, &database.password)
            .connect(NoTls)
            .await?;
        tokio::spawn(connection);
        owner
            .batch_execute(&format!(
                "alter role \"{}\" password '{password}'",
                self.role.replace('"', "\"\"")
            ))
            .await?;

        let mut config = database.config(&self.role, &password);
        config.options(format!(
            "-c default_transaction_read_only=on -c statement_timeout={}",
            STATEMENT_TIMEOUT.as_millis()
        ));
        let (client, connection) = config.connect(NoTls).await?;
        tokio::spawn(connection);
        Ok(client)
    }
}

/// 32 random bytes, as hex.
fn password() -> String {
    let mut bytes = [0u8; 32];
    ant_library::rng::Rng::fill(&ant_library::rng::SystemRng, &mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Deserialize)]
pub struct QueryRequest {
    pub sql: String,
}

/// The last statement's answer: its columns, and each row's values as Postgres writes them.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Answer {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
}

type QueryError = (StatusCode, Json<Value>);

fn refused(message: impl Into<String>) -> QueryError {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": message.into() })),
    )
}

/// Run `sql` as `role`: 400 with Postgres's words for a query it refuses, or one past ROW_LIMIT.
pub async fn query(database: &Database, role: &QueryRole, sql: &str) -> Result<Answer, QueryError> {
    let client = role.connect(database).await.map_err(|e| {
        warn!("ANT-ERR-202: logging in to query: {e:#}");
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "the database can't be reached" })),
        )
    })?;

    let postgres_error = |e: tokio_postgres::Error| match e.as_db_error() {
        Some(db) => refused(db.message()),
        None => refused(e.to_string()),
    };
    let stream = client.simple_query_raw(sql).await.map_err(postgres_error)?;
    futures::pin_mut!(stream);

    let mut answer = Answer {
        columns: vec![],
        rows: vec![],
    };
    while let Some(message) = stream.next().await {
        match message.map_err(postgres_error)? {
            SimpleQueryMessage::RowDescription(columns) => {
                answer.columns = columns.iter().map(|c| c.name().to_string()).collect();
                answer.rows.clear();
            }
            SimpleQueryMessage::Row(row) => {
                if answer.rows.len() == ROW_LIMIT {
                    return Err(refused(format!(
                        "the answer has more than {ROW_LIMIT} rows: aggregate, or add a limit"
                    )));
                }
                answer.rows.push(
                    (0..row.len())
                        .map(|i| row.get(i).map(str::to_string))
                        .collect(),
                );
            }
            _ => {}
        }
    }
    Ok(answer)
}
