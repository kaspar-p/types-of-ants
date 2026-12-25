//! Each COPY running in the database's server, as metrics: like ant-data-silo's subscription
//! copying a source's table, which takes hours for a big one on a host's SD card. Its rows so far
//! give its rate, and with the rows Postgres estimates the source's table has, which every hand
//! reports of its own database, how long it has left.

use std::{collections::HashMap, time::Duration};

use tokio_postgres::NoTls;
use tracing::warn;

use crate::{
    metrics::{CopyLabels, Metrics, TableLabels},
    state::Database,
};

/// How often the copies are read: about as often as Prometheus scrapes.
pub const INTERVAL: Duration = Duration::from_secs(15);

/// Set the metrics to the copies running now, and only those: a copy that ended is no longer
/// reported. pg_stat_progress_copy is the whole server's, but a table is named only from inside
/// its own database, so each database a copy runs in is asked for its tables' names.
pub async fn report(database: &Database, metrics: &Metrics) -> Result<(), anyhow::Error> {
    let client = connect(database, &database.name).await?;
    let copies = client
        .query(
            "select datname::text, relid, command, tuples_processed, bytes_processed
             from pg_stat_progress_copy where relid <> 0",
            &[],
        )
        .await?;

    let mut names: HashMap<(String, u32), String> = HashMap::new();
    for row in &copies {
        let (datname, relid): (String, u32) = (row.get(0), row.get(1));
        if names.contains_key(&(datname.clone(), relid)) {
            continue;
        }
        let client = connect(database, &datname).await?;
        let name: Option<String> = client
            .query_opt(
                &format!(
                    "select {TABLE_NAME} from pg_class c
                     join pg_namespace n on n.oid = c.relnamespace where c.oid = $1"
                ),
                &[&relid],
            )
            .await?
            .map(|row| row.get(0));
        names.insert((datname, relid), name.unwrap_or_else(|| relid.to_string()));
    }

    metrics.copy_rows.clear();
    metrics.copy_bytes.clear();
    for row in &copies {
        let (datname, relid): (String, u32) = (row.get(0), row.get(1));
        let labels = CopyLabels {
            table: names[&(datname.clone(), relid)].clone(),
            database: datname,
            command: row.get(2),
        };
        metrics.copy_rows.get_or_create(&labels).set(row.get(3));
        metrics.copy_bytes.get_or_create(&labels).set(row.get(4));
    }

    // Postgres's estimate from its last analyze, -1 for a table never analyzed, which isn't
    // reported. Counting the rows would read every one.
    let tables = client
        .query(
            &format!(
                "select {TABLE_NAME}, c.reltuples::bigint from pg_class c
                 join pg_namespace n on n.oid = c.relnamespace
                 where c.relkind in ('r', 'p') and c.reltuples >= 0
                   and n.nspname <> 'information_schema' and n.nspname not like 'pg\\_%'"
            ),
            &[],
        )
        .await?;
    metrics.table_rows.clear();
    for row in &tables {
        metrics
            .table_rows
            .get_or_create(&TableLabels { table: row.get(0) })
            .set(row.get(1));
    }
    Ok(())
}

/// A table's name in metrics, from `c`, its pg_class row, and `n`, its schema's pg_namespace row:
/// both, like typesofants.web_action or public.archive_object.
const TABLE_NAME: &str = "format('%s.%s', n.nspname, c.relname)";

/// Report the copies every INTERVAL, for as long as the hand runs.
pub async fn report_forever(database: Database, metrics: Metrics) {
    let mut interval = tokio::time::interval(INTERVAL);
    loop {
        interval.tick().await;
        if let Err(e) = report(&database, &metrics).await {
            warn!("ANT-ERR-209: reading the server's copies: {e:#}");
        }
    }
}

async fn connect(database: &Database, name: &str) -> Result<tokio_postgres::Client, anyhow::Error> {
    let mut config = database.config(&database.user, &database.password);
    config.dbname(name);
    let (client, connection) = config.connect(NoTls).await?;
    tokio::spawn(connection);
    Ok(client)
}
