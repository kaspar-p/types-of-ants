use std::time::Duration;

use ant_base_db::{copies, metrics::Metrics};
use ant_library::metrics::Registry;
use ant_library_test::db::TestDatabase;
use bytes::Bytes;
use futures::SinkExt;
use tokio_postgres::NoTls;
use tracing_test::traced_test;

use crate::fixture::database;

/// The metrics' text, as Prometheus scrapes it.
fn scrape(registry: &Registry) -> String {
    let mut text = String::new();
    prometheus_client::encoding::text::encode(&mut text, registry).unwrap();
    text
}

/// A COPY in a database of the server other than the hand's own, like ant-data-silo's
/// subscription copying a source's table into the source's database, is named by its database
/// and table, with the rows it has taken so far: their rate is how fast it goes.
#[tokio::test]
#[traced_test]
async fn copies_report_each_copy_in_flight_by_database_and_table() {
    let db = TestDatabase::new("ant-data-silo").await;
    let hand_database = database(&db);
    let (owner, connection) = hand_database
        .config(&hand_database.user, &hand_database.password)
        .connect(NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);
    owner
        .batch_execute("create database ant_data_farm")
        .await
        .unwrap();

    let mut source = hand_database.clone();
    source.name = "ant_data_farm".to_string();
    let (copier, connection) = source
        .config(&source.user, &source.password)
        .connect(NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);
    copier
        .batch_execute("create schema typesofants; create table typesofants.web_action (id int)")
        .await
        .unwrap();
    let sink = copier
        .copy_in::<_, Bytes>("copy typesofants.web_action from stdin")
        .await
        .unwrap();
    futures::pin_mut!(sink);
    // The server reads a copy's rows 64 kB at a time: enough for it to have taken some.
    sink.send(Bytes::from("1\n".repeat(100_000))).await.unwrap();
    sink.flush().await.unwrap();

    let mut registry = Registry::default();
    let metrics = Metrics::register(&mut registry);
    let series = r#"copy_rows{database="ant_data_farm",table="typesofants.web_action",command="COPY FROM"} "#;
    let started = std::time::Instant::now();
    loop {
        copies::report(&hand_database, &metrics).await.unwrap();
        let rows = scrape(&registry)
            .lines()
            .find_map(|line| line.strip_prefix(series).map(|v| v.parse::<i64>().unwrap()));
        if rows.is_some_and(|rows| rows > 0) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{}",
            scrape(&registry)
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Once the copy ends it's no longer reported.
    sink.finish().await.unwrap();
    copies::report(&hand_database, &metrics).await.unwrap();
    assert!(
        !scrape(&registry).contains("copy_rows{"),
        "{}",
        scrape(&registry)
    );
}

/// Every table of the hand's own database, with the rows Postgres estimates it has: what a copy
/// of it has to take, so its rows so far say how long it has left.
#[tokio::test]
#[traced_test]
async fn copies_report_each_tables_estimated_rows() {
    let db = TestDatabase::new("ant-data-farm").await;
    let hand_database = database(&db);
    let (client, connection) = hand_database
        .config(&hand_database.user, &hand_database.password)
        .connect(NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);
    client
        .batch_execute(
            "create schema typesofants;
             create table typesofants.web_action (id int);
             insert into typesofants.web_action select generate_series(1, 1000);
             create table public.never_analyzed (id int);
             analyze typesofants.web_action;",
        )
        .await
        .unwrap();

    let mut registry = Registry::default();
    let metrics = Metrics::register(&mut registry);
    copies::report(&hand_database, &metrics).await.unwrap();

    let text = scrape(&registry);
    assert!(
        text.contains(r#"table_rows{table="typesofants.web_action"} 1000"#),
        "{text}"
    );
    assert!(!text.contains("never_analyzed"), "{text}");
}
