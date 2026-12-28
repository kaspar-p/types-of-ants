//! ant-zookeeper's way in: a role named after its identity, which logs in by its certificate and
//! may act as the database's owner, as each migration runs. The hand makes it, through the socket,
//! so a database is ant-zookeeper's to migrate from its first start, before any caller's role
//! exists (docs/design/2026-12-13-mtls.md, Postgres).

use std::time::Duration;

use ant_library::identity;
use anyhow::Context;
use tracing::{info, warn};

use crate::state::Database;

/// How long the hand waits for its database between tries, at its start.
const RETRY: Duration = Duration::from_secs(2);

/// Makes ant-zookeeper's role, if it isn't there, a member of the owner it may act as.
pub async fn admit_zookeeper(database: &Database) -> Result<(), anyhow::Error> {
    let (client, connection) = database
        .config(&database.user)
        .connect(tokio_postgres::NoTls)
        .await
        .context("connecting to admit ant-zookeeper")?;
    tokio::spawn(connection);
    let role = ident(&identity::zookeeper_name());
    client
        .batch_execute(&format!(
            "do $$ begin
               if not exists (select 1 from pg_roles where rolname = {name}) then
                 create role {role} login;
               end if;
             end $$;
             grant {owner} to {role};",
            name = literal(&identity::zookeeper_name()),
            owner = ident(&database.user),
        ))
        .await
        .context("admitting ant-zookeeper")?;
    Ok(())
}

/// Admits ant-zookeeper once the database takes connections, at the hand's start.
pub async fn admit_zookeeper_once_up(database: Database) {
    loop {
        match admit_zookeeper(&database).await {
            Ok(()) => {
                info!("{} may migrate the database", identity::zookeeper_name());
                return;
            }
            Err(e) => warn!("ANT-ERR-225: can't admit ant-zookeeper yet: {e:#}"),
        }
        tokio::time::sleep(RETRY).await;
    }
}

/// `name` as an SQL identifier.
fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `value` as an SQL string literal.
fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}
