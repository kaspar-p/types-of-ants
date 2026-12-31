use std::{fs, path::PathBuf, time::Duration};

use ant_library::db::TypesOfAntsDatabase;
use ant_library_test::db::TestDatabase;
use ant_zookeeper::event_loop::{
    analytics::{sync, QUERY_ROLE},
    migrate::{apply_pending, MigrationTarget},
};
use ant_zookeeper_db::AntZooStorageClient;
use tempfile::TempDir;
use tokio_postgres::{Client, NoTls, SimpleQueryMessage};
use tracing_test::traced_test;

/// A source database's first migrations: the table counting them, and users whose password hash
/// is marked sensitive, as a migration marks one.
const BOOTSTRAP: &str = "
BEGIN;
create table migration (
  migration_seq serial primary key,
  migration_label text not null
);
create table registered_user (
  user_id serial primary key,
  user_name text not null,
  password_hash text
);
comment on column registered_user.password_hash is 'sensitive: an argon2 hash';
insert into registered_user (user_name, password_hash) values ('alice', 'argon2-alice');
insert into migration (migration_label) values ('bootstrap');
COMMIT;
";

/// How long a change may take to reach the silo: logical replication applies within a second,
/// a new table's copy and a subscription's start within a few.
const STREAMED_WITHIN: Duration = Duration::from_secs(30);

fn target(db: &TestDatabase) -> MigrationTarget {
    MigrationTarget::local(&db.config.host, db.config.port)
}

/// A source database, migrated with `BOOTSTRAP`.
async fn source() -> (TestDatabase, MigrationTarget) {
    let db = TestDatabase::new("ant-data-farm").await;
    let target = target(&db);
    migrate(&target, "001_bootstrap.sql", BOOTSTRAP).await;
    (db, target)
}

/// ant-data-silo, with its own migrations, as its first start applies them.
async fn silo() -> (TestDatabase, MigrationTarget) {
    let db = TestDatabase::new("ant-data-silo").await;
    let target = target(&db);
    let migrations = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ant-data-silo/migrations");
    apply_pending(&target, &migrations).await.unwrap();
    (db, target)
}

/// Apply one migration to `target`, as ant-zookeeper's database_migration step does.
async fn migrate(target: &MigrationTarget, name: &str, sql: &str) {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join(name), sql).unwrap();
    apply_pending(target, dir.path()).await.unwrap();
}

async fn connect(target: &MigrationTarget) -> Client {
    connect_as(target, ant_library::db::OWNER).await
}

/// `target` as `role`, through the test database's socket, which lets anyone in.
async fn connect_as(target: &MigrationTarget, role: &str) -> Client {
    let (client, connection) = tokio_postgres::Config::new()
        .host(&target.host)
        .port(target.port)
        .user(role)
        .dbname(&target.database)
        .connect(NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);
    client
}

/// The silo's database as /query reads it: logged in as the query role.
async fn reader(silo: &MigrationTarget) -> Client {
    connect_as(silo, QUERY_ROLE).await
}

/// Each row of `sql`'s answer, its values as text, NULL as "null".
async fn rows(client: &Client, sql: &str) -> Result<Vec<Vec<String>>, tokio_postgres::Error> {
    Ok(client
        .simple_query(sql)
        .await?
        .into_iter()
        .filter_map(|m| match m {
            SimpleQueryMessage::Row(row) => Some(
                (0..row.len())
                    .map(|i| row.get(i).unwrap_or("null").to_string())
                    .collect(),
            ),
            _ => None,
        })
        .collect())
}

/// `sql`'s rows once they're `expected`, or a panic with the last answer after STREAMED_WITHIN.
async fn eventually(client: &Client, sql: &str, expected: &[&[&str]]) {
    let started = std::time::Instant::now();
    loop {
        let last = rows(client, sql).await;
        if let Ok(rows) = &last {
            if rows
                .iter()
                .map(|r| r.iter().map(String::as_str).collect::<Vec<_>>())
                .eq(expected.iter().map(|r| r.to_vec()))
            {
                return;
            }
        }
        if started.elapsed() > STREAMED_WITHIN {
            panic!("{sql} answered {last:?}, not {expected:?}");
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The columns of `table` in schema `schema` of the silo's database.
async fn columns(client: &Client, schema: &str, table: &str) -> Vec<String> {
    rows(
        client,
        &format!(
            "select column_name from information_schema.columns
             where table_schema = '{schema}' and table_name = '{table}' order by ordinal_position"
        ),
    )
    .await
    .unwrap()
    .into_iter()
    .map(|mut r| r.remove(0))
    .collect()
}

/// A source's tables are read in the silo's database under the source project's name.
#[tokio::test]
#[traced_test]
async fn sync_streams_each_table_under_the_sources_name() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);

    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();

    let reader = reader(&silo).await;
    eventually(
        &reader,
        "select user_id, user_name from ant_data_farm.registered_user",
        &[&["1", "alice"]],
    )
    .await;
    connect(&source)
        .await
        .batch_execute("insert into registered_user (user_name) values ('bob')")
        .await
        .unwrap();
    eventually(
        &reader,
        "select user_id, user_name from ant_data_farm.registered_user order by user_id",
        &[&["1", "alice"], &["2", "bob"]],
    )
    .await;
}

/// A source made again, a new database under the same project, has no slot for the silo's
/// subscription to stream from: the silo copies it again and streams it, as for a new source.
#[tokio::test]
#[traced_test]
async fn sync_streams_a_source_made_again() {
    let ((_old, old), (_silo, silo)) = (source().await, silo().await);
    sync("ant-data-farm", &old, Some(&silo)).await.unwrap();
    let reader = reader(&silo).await;
    eventually(
        &reader,
        "select user_name from ant_data_farm.registered_user",
        &[&["alice"]],
    )
    .await;

    let (_new, new) = source().await;
    connect(&new)
        .await
        .batch_execute("update registered_user set user_name = 'carol'")
        .await
        .unwrap();
    sync("ant-data-farm", &new, Some(&silo)).await.unwrap();
    connect(&new)
        .await
        .batch_execute("insert into registered_user (user_name) values ('dave')")
        .await
        .unwrap();

    eventually(
        &reader,
        "select user_name from ant_data_farm.registered_user order by user_id",
        &[&["carol"], &["dave"]],
    )
    .await;
}

/// A column a migration marks sensitive never leaves the source: not in the mirror, not in the
/// changelog, not even as a column.
#[tokio::test]
#[traced_test]
async fn sync_never_streams_a_column_marked_sensitive() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);

    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();

    let reader = reader(&silo).await;
    eventually(
        &reader,
        "select count(*) from ant_data_farm.registered_user",
        &[&["1"]],
    )
    .await;
    assert_eq!(
        columns(&reader, "ant_data_farm", "registered_user").await,
        vec!["user_id", "user_name"]
    );
    assert!(
        !columns(&reader, "ant_data_farm_changes", "registered_user")
            .await
            .contains(&"password_hash".to_string())
    );
}

/// The secrets each real source holds, as its own migrations mark them, never reach the silo.
#[tokio::test]
#[traced_test]
async fn sync_never_streams_a_real_sources_secrets() {
    let (_silo, silo) = silo().await;
    let projects = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let secrets: [(&str, &[(&str, &str)]); 2] = [
        (
            "ant-data-farm",
            &[
                ("registered_user", "password_hash"),
                ("verification_attempt", "one_time_code"),
                ("api_token", "api_token_hash"),
            ],
        ),
        (
            "ant-archive-db",
            &[
                ("archive_client", "token_hash"),
                ("archive_object", "encrypted_dek"),
                ("archive_object", "tek_derivation_key"),
            ],
        ),
    ];
    let mut sources = vec![];
    for (project, _) in &secrets {
        let db = TestDatabase::new(project).await;
        let source = target(&db);
        apply_pending(&source, &projects.join(project).join("migrations"))
            .await
            .unwrap();
        sync(project, &source, Some(&silo)).await.unwrap();
        sources.push(db);
    }

    let reader = reader(&silo).await;
    for (project, columns_of) in &secrets {
        let schema = project.replace('-', "_");
        for (table, secret) in *columns_of {
            let mirrored = columns(&reader, &schema, table).await;
            assert!(!mirrored.is_empty(), "{schema}.{table} isn't mirrored");
            assert!(
                !mirrored.contains(&secret.to_string()),
                "{schema}.{table}: {mirrored:?}"
            );
            let changes = columns(&reader, &format!("{schema}_changes"), table).await;
            assert!(
                !changes.contains(&secret.to_string()),
                "{schema}_changes.{table}: {changes:?}"
            );
        }
    }
}

/// The silo reads a source's tables by name alone, so two of one name in two schemas are refused,
/// not one of them silently hidden.
#[tokio::test]
#[traced_test]
async fn sync_refuses_two_tables_of_one_name() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);
    migrate(
        &source,
        "002_archive.sql",
        "create schema archive;
         create table archive.registered_user (user_id int primary key);
         insert into migration (migration_label) values ('archive');",
    )
    .await;

    let error = sync("ant-data-farm", &source, Some(&silo))
        .await
        .unwrap_err();

    assert!(
        format!("{error:#}").contains("archive.registered_user"),
        "{error:#}"
    );
}

/// Every insert, update and delete is a row of the changelog, in the order the source committed
/// them, with the source's commit time.
#[tokio::test]
#[traced_test]
async fn sync_records_each_change_with_its_commit_time() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();
    let reader = reader(&silo).await;
    eventually(
        &reader,
        "select count(*) from ant_data_farm.registered_user",
        &[&["1"]],
    )
    .await;

    connect(&source)
        .await
        .batch_execute(
            "insert into registered_user (user_name) values ('bob');
             update registered_user set user_name = 'alicia' where user_id = 1;
             delete from registered_user where user_id = 2;",
        )
        .await
        .unwrap();

    eventually(
        &reader,
        "select _op, user_id, user_name, _committed_at is not null
         from ant_data_farm_changes.registered_user order by _seq",
        &[
            &["insert", "1", "alice", "t"],
            &["insert", "2", "bob", "t"],
            &["update", "1", "alicia", "t"],
            &["delete", "2", "bob", "t"],
        ],
    )
    .await;
}

/// A migration's new column stops the stream until the next sync gives the silo the column, then
/// the rows the migration wrote arrive with it.
#[tokio::test]
#[traced_test]
async fn sync_adds_a_migrations_columns_and_streams_what_it_wrote() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();
    let reader = reader(&silo).await;
    eventually(
        &reader,
        "select count(*) from ant_data_farm.registered_user",
        &[&["1"]],
    )
    .await;

    migrate(
        &source,
        "002_email.sql",
        "BEGIN;
         alter table registered_user add column email text;
         update registered_user set email = user_name || '@typesofants.org';
         insert into migration (migration_label) values ('email');
         COMMIT;",
    )
    .await;
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();

    eventually(
        &reader,
        "select user_name, email from ant_data_farm.registered_user",
        &[&["alice", "alice@typesofants.org"]],
    )
    .await;
}

/// A table a migration creates is copied whole once the next sync subscribes to it.
#[tokio::test]
#[traced_test]
async fn sync_copies_a_new_tables_rows() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();

    migrate(
        &source,
        "002_ant.sql",
        "BEGIN;
         create table ant (ant_id serial primary key, content text not null);
         insert into ant (content) values ('ant who reads the changelog');
         insert into migration (migration_label) values ('ant');
         COMMIT;",
    )
    .await;
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();

    eventually(
        &reader(&silo).await,
        "select content from ant_data_farm.ant",
        &[&["ant who reads the changelog"]],
    )
    .await;
}

/// A sensitive column a migration adds is marked before anything is written to it, and never
/// streams; the rest of the table keeps streaming.
#[tokio::test]
#[traced_test]
async fn sync_never_streams_a_sensitive_column_a_migration_adds() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();

    migrate(
        &source,
        "002_otp.sql",
        "BEGIN;
         alter table registered_user add column one_time_code text;
         comment on column registered_user.one_time_code is 'sensitive: a two-factor code';
         update registered_user set one_time_code = '123456';
         insert into migration (migration_label) values ('otp');
         COMMIT;",
    )
    .await;
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();
    connect(&source)
        .await
        .batch_execute(
            "insert into registered_user (user_name, one_time_code) values ('bob', '654321')",
        )
        .await
        .unwrap();

    let reader = reader(&silo).await;
    eventually(
        &reader,
        "select user_name from ant_data_farm.registered_user order by user_id",
        &[&["alice"], &["bob"]],
    )
    .await;
    assert_eq!(
        columns(&reader, "ant_data_farm", "registered_user").await,
        vec!["user_id", "user_name"]
    );
}

/// A key is how the silo names a row, so every table has one: a migration making a table
/// without one fails, and the source keeps no such table.
#[tokio::test]
#[traced_test]
async fn making_a_table_without_a_primary_key_fails_its_migration() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();

    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("002_visit.sql"),
        "BEGIN;
         create table visit (path text);
         insert into migration (migration_label) values ('visit');
         COMMIT;",
    )
    .unwrap();

    let error = apply_pending(&source, dir.path()).await.unwrap_err();
    assert!(format!("{error:#}").contains("visit"), "{error:#}");
    assert_eq!(
        rows(
            &connect(&source).await,
            "select count(*) from pg_class where relname = 'visit'"
        )
        .await
        .unwrap(),
        vec![vec!["0".to_string()]]
    );
}

/// A service, which doesn't own the publication, makes temporary tables, like ant-archive's
/// vacuum's list of objects to purge. A temporary table is never published, so making one leaves
/// the publication alone, and the service's statement works.
#[tokio::test]
#[traced_test]
async fn a_service_makes_temporary_tables_on_a_streamed_source() {
    let (_s, source) = source().await;
    sync("ant-data-farm", &source, None).await.unwrap();
    connect(&source)
        .await
        .batch_execute(
            "create role service login;
             grant select on registered_user to service;",
        )
        .await
        .unwrap();
    let service = connect_as(&source, "service").await;

    for sql in [
        "create temporary table named as select user_id from registered_user",
        "create temporary table empty (x int primary key)",
        "alter table empty add column y int",
        "comment on column empty.y is 'sensitive'",
    ] {
        let answer = rows(&service, sql).await;
        assert!(answer.is_ok(), "{sql} answered {answer:?}");
    }
}

/// A key is how the silo names a row, so marking one sensitive is refused, failing its
/// migration, instead of failing every later write to the table.
#[tokio::test]
#[traced_test]
async fn marking_a_key_column_sensitive_fails_its_migration() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();

    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("002_key.sql"),
        "BEGIN;
         comment on column registered_user.user_id is 'sensitive';
         insert into migration (migration_label) values ('key');
         COMMIT;",
    )
    .unwrap();

    let error = apply_pending(&source, dir.path()).await.unwrap_err();
    assert!(
        format!("{error:#}").contains("registered_user"),
        "{error:#}"
    );
    connect(&source)
        .await
        .batch_execute("update registered_user set user_name = 'alicia'")
        .await
        .unwrap();
}

/// The query role reads and nothing else.
#[tokio::test]
#[traced_test]
async fn the_query_role_only_reads() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();
    let reader = reader(&silo).await;
    eventually(
        &reader,
        "select count(*) from ant_data_farm.registered_user",
        &[&["1"]],
    )
    .await;

    for sql in [
        "insert into ant_data_farm.registered_user (user_id, user_name) values (9, 'mallory')",
        "set default_transaction_read_only = off; delete from ant_data_farm.registered_user",
        "create table public.mine (x int)",
        "create temporary table mine (x int)",
    ] {
        let answer = rows(&reader, sql).await;
        assert!(answer.is_err(), "{sql} answered {answer:?}");
    }
    // The reader's login for each source is in its user mapping, which it may not read.
    assert_eq!(
        rows(
            &reader,
            "select count(*) from pg_user_mappings where umoptions is not null"
        )
        .await
        .unwrap(),
        vec![vec!["0".to_string()]]
    );
    eventually(
        &reader,
        "select count(*) from ant_data_farm.registered_user",
        &[&["1"]],
    )
    .await;
}

/// A person's mistake in a query is answered to them, and isn't the silo's error: written to its
/// log at error, it alerted as ant-data-silo.log.errors. Anyone else's errors still are.
#[tokio::test]
#[traced_test]
async fn the_query_roles_mistakes_alone_stay_out_of_the_log() {
    let (db, silo) = silo().await;

    let answer = rows(
        &reader(&silo).await,
        "select readers_mistake from migration",
    )
    .await;
    assert!(answer.is_err(), "the reader's mistake answered {answer:?}");
    let answer = rows(
        &connect(&silo).await,
        "select owners_mistake from migration",
    )
    .await;
    assert!(answer.is_err(), "the owner's mistake answered {answer:?}");

    // Each backend writes its error before answering it, so both are in the log by now.
    let log = db.server_log();
    assert!(log.contains("owners_mistake"), "{log}");
    assert!(!log.contains("readers_mistake"), "{log}");
}

/// In an environment without a silo, a source still keeps its publication, so it streams from the
/// moment one runs.
#[tokio::test]
#[traced_test]
async fn sync_without_a_silo_keeps_the_sources_publication() {
    let (_s, source) = source().await;

    sync("ant-data-farm", &source, None).await.unwrap();

    assert_eq!(
        rows(
            &connect(&source).await,
            "select tablename, array_to_string(attnames, ',') from pg_publication_tables order by tablename"
        )
        .await
        .unwrap(),
        vec![
            vec!["migration".to_string(), "migration_seq,migration_label".to_string()],
            vec!["registered_user".to_string(), "user_id,user_name".to_string()],
        ]
    );
}

/// A second sync with nothing new changes nothing, and the stream goes on.
#[tokio::test]
#[traced_test]
async fn sync_twice_keeps_streaming() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);

    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();
    connect(&source)
        .await
        .batch_execute("insert into registered_user (user_name) values ('bob')")
        .await
        .unwrap();

    let reader = reader(&silo).await;
    eventually(
        &reader,
        "select user_name from ant_data_farm.registered_user order by user_id",
        &[&["alice"], &["bob"]],
    )
    .await;
    eventually(
        &reader,
        "select _op, user_name from ant_data_farm_changes.registered_user order by _seq",
        &[&["insert", "alice"], &["insert", "bob"]],
    )
    .await;
}

/// A sync with nothing to change in a mirror table doesn't wait on it while the subscription
/// copies into it, which takes hours for a large table: replication behind the sync would wait
/// too.
#[tokio::test]
#[traced_test]
async fn sync_never_waits_on_a_table_being_copied() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();
    eventually(
        &reader(&silo).await,
        "select user_name from ant_data_farm.registered_user",
        &[&["alice"]],
    )
    .await;
    // The lock a copy into the table holds.
    let copy = connect(&MigrationTarget {
        database: "ant_data_farm".to_string(),
        ..silo.clone()
    })
    .await;
    copy.batch_execute("begin; lock table public.registered_user in row exclusive mode")
        .await
        .unwrap();

    tokio::time::timeout(STREAMED_WITHIN, sync("ant-data-farm", &source, Some(&silo)))
        .await
        .expect("the sync waited on the copy")
        .unwrap();
}

/// A sync that fails partway, like one whose connection a host's reboot closes while it waits on
/// a mirror table a copy holds, leaves the subscription logging into the source: replication goes
/// on, after a reconnect too.
#[tokio::test]
#[traced_test]
async fn sync_that_fails_keeps_streaming() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();
    let reader = reader(&silo).await;
    eventually(
        &reader,
        "select user_name from ant_data_farm.registered_user",
        &[&["alice"]],
    )
    .await;
    let silo_source = MigrationTarget {
        database: "ant_data_farm".to_string(),
        ..silo.clone()
    };
    let holder = connect(&silo_source).await;
    holder
        .batch_execute("begin; lock table public.registered_user")
        .await
        .unwrap();

    let failing = tokio::spawn({
        let (source, silo) = (source.clone(), silo.clone());
        async move { sync("ant-data-farm", &source, Some(&silo)).await }
    });
    let killer = connect(&silo_source).await;
    eventually(
        &killer,
        "select count(*) from pg_stat_activity
         where backend_type = 'client backend' and wait_event_type = 'Lock'",
        &[&["1"]],
    )
    .await;
    killer
        .batch_execute(
            "select pg_terminate_backend(pid) from pg_stat_activity
             where backend_type = 'client backend' and wait_event_type = 'Lock'",
        )
        .await
        .unwrap();
    assert!(failing.await.unwrap().is_err());
    holder.batch_execute("rollback").await.unwrap();

    let source_client = connect(&source).await;
    source_client
        .batch_execute(
            "select pg_terminate_backend(pid) from pg_stat_activity where backend_type = 'walsender';
             insert into registered_user (user_name) values ('bob');",
        )
        .await
        .unwrap();

    eventually(
        &reader,
        "select user_name from ant_data_farm.registered_user order by user_id",
        &[&["alice"], &["bob"]],
    )
    .await;
}

/// A sync that fails partway leaves the silo reading the source's mirror, on a server that asks
/// for the reader's password too.
#[tokio::test]
#[traced_test]
async fn sync_that_fails_keeps_reading() {
    let ((_s, source), (_silo, silo)) = (source().await, silo().await);
    sync("ant-data-farm", &source, Some(&silo)).await.unwrap();
    eventually(
        &reader(&silo).await,
        "select user_name from ant_data_farm.registered_user",
        &[&["alice"]],
    )
    .await;
    let silo_source = MigrationTarget {
        database: "ant_data_farm".to_string(),
        ..silo.clone()
    };
    // An uncommitted grant on the changelog's schema holds its catalog row, which the sync's
    // grant to the reader waits on, after the mirror is made.
    let holder = connect(&silo_source).await;
    holder
        .batch_execute(&format!(
            "begin; grant usage on schema changelog to {QUERY_ROLE}"
        ))
        .await
        .unwrap();

    let failing = tokio::spawn({
        let (source, silo) = (source.clone(), silo.clone());
        async move { sync("ant-data-farm", &source, Some(&silo)).await }
    });
    let killer = connect(&silo_source).await;
    eventually(
        &killer,
        "select count(*) from pg_stat_activity
         where backend_type = 'client backend' and wait_event_type = 'Lock'",
        &[&["1"]],
    )
    .await;
    killer
        .batch_execute(
            "select pg_terminate_backend(pid) from pg_stat_activity
             where backend_type = 'client backend' and wait_event_type = 'Lock'",
        )
        .await
        .unwrap();
    assert!(failing.await.unwrap().is_err());
    holder.batch_execute("rollback").await.unwrap();

    // A new session, as each query is: postgres_fdw keeps a session's connection to the source,
    // logged into before the sync.
    eventually(
        &reader(&silo).await,
        "select user_name from ant_data_farm.registered_user",
        &[&["alice"]],
    )
    .await;
}

/// A silo's or source's manifest comes from its newest revision whose builds are all in, not one
/// still uploading.
#[tokio::test]
#[traced_test]
async fn latest_activated_revision_passes_over_one_still_uploading() {
    let guard = TestDatabase::new("ant-zookeeper-db").await;
    let db = AntZooStorageClient::connect(&guard.config).await.unwrap();
    assert_eq!(
        db.get_latest_activated_revision("ant-data-silo")
            .await
            .unwrap(),
        None
    );

    let activated = db.create_revision("ant-data-silo").await.unwrap();
    assert!(db.activate_revision(&activated).await.unwrap());
    db.create_revision("ant-data-silo").await.unwrap();

    assert_eq!(
        db.get_latest_activated_revision("ant-data-silo")
            .await
            .unwrap(),
        Some(activated)
    );
}
