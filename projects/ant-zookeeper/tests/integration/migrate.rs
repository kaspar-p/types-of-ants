use std::{fs, path::Path};

use ant_library_test::db::TestDatabase;
use ant_zookeeper::event_loop::migrate::{apply_pending, MigrationTarget};
use tempfile::TempDir;
use tokio_postgres::NoTls;
use tracing_test::traced_test;

/// A database's first migration, which every database starts with: the table counting them.
const FIRST: &str = "
BEGIN;
create table migration (
  migration_seq serial primary key,
  migration_label text not null
);
insert into migration (migration_label) values ('bootstrap');
COMMIT;
";

fn migration(dir: &Path, name: &str, sql: &str) {
    fs::write(dir.join(name), sql).unwrap();
}

/// A migration that creates `table` and counts itself, like every migration does.
fn table_migration(table: &str) -> String {
    format!(
        "BEGIN;\ncreate table {table} (id int);\ninsert into migration (migration_label) values \
         ('{table}');\nCOMMIT;\n"
    )
}

/// The database to migrate, with the secrets its shell migrations get.
fn target(db: &TestDatabase) -> MigrationTarget {
    MigrationTarget {
        host: db.config.host.clone(),
        port: db.config.port,
        database: db.config.database_name.clone(),
        user: db.config.database_user.clone(),
        password: db.config.database_password.clone(),
        monitoring_password: Some("monitoring".to_string()),
        tls: None,
    }
}

async fn tables(db: &TestDatabase) -> Vec<String> {
    let (client, connection) = tokio_postgres::connect(
        &format!(
            "host={} port={} user={} password={} dbname={}",
            db.config.host,
            db.config.port,
            db.config.database_user,
            db.config.database_password,
            db.config.database_name
        ),
        NoTls,
    )
    .await
    .unwrap();
    tokio::spawn(connection);
    let mut names: Vec<String> = client
        .query(
            "select tablename from pg_tables where schemaname = 'public'",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    names.sort();
    names
}

/// Like scripts/migrate.sh: every migration numbered above the highest applied one, in order, so
/// none runs twice.
#[tokio::test]
#[traced_test]
async fn migrate_applies_the_migrations_above_the_highest_applied() {
    let db = TestDatabase::new("ant-data-farm").await;
    let migrations = TempDir::new().unwrap();
    migration(migrations.path(), "001_bootstrap.sql", FIRST);
    migration(migrations.path(), "002_ant.sql", &table_migration("ant"));
    let target = target(&db);

    let applied = apply_pending(&target, migrations.path()).await.unwrap();
    assert_eq!(applied, vec!["001_bootstrap.sql", "002_ant.sql"]);

    migration(
        migrations.path(),
        "003_release.sql",
        &table_migration("release"),
    );
    let applied = apply_pending(&target, migrations.path()).await.unwrap();

    assert_eq!(applied, vec!["003_release.sql"]);
    assert_eq!(tables(&db).await, vec!["ant", "migration", "release"]);
}

#[tokio::test]
#[traced_test]
async fn migrate_applies_nothing_when_up_to_date() {
    let db = TestDatabase::new("ant-data-farm").await;
    let migrations = TempDir::new().unwrap();
    migration(migrations.path(), "001_bootstrap.sql", FIRST);
    let target = target(&db);
    apply_pending(&target, migrations.path()).await.unwrap();

    let applied = apply_pending(&target, migrations.path()).await.unwrap();

    assert!(applied.is_empty());
}

/// A failed migration stops the step: the ones after it would build on it.
#[tokio::test]
#[traced_test]
async fn migrate_stops_at_a_failing_migration() {
    let db = TestDatabase::new("ant-data-farm").await;
    let migrations = TempDir::new().unwrap();
    migration(migrations.path(), "001_bootstrap.sql", FIRST);
    migration(
        migrations.path(),
        "002_broken.sql",
        "select * from no_such_table;",
    );
    migration(
        migrations.path(),
        "003_release.sql",
        &table_migration("release"),
    );

    let result = apply_pending(&target(&db), migrations.path()).await;

    let err = format!("{:#}", result.unwrap_err());
    assert!(err.contains("002_broken.sql"), "{err}");
    assert_eq!(tables(&db).await, vec!["migration"]);
}

/// Shell migrations, like resetting the monitoring user's password, get what scripts/migrate.sh
/// gave them: the user, database and monitoring password files, the host and port, and
/// PGPASSWORD. The files exist only while the migration runs.
#[tokio::test]
#[traced_test]
async fn migrate_runs_shell_migrations_with_the_secret_files() {
    let db = TestDatabase::new("ant-data-farm").await;
    let (migrations, out_dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let out = out_dir.path().join("out");
    let files = out_dir.path().join("files");
    migration(migrations.path(), "001_bootstrap.sql", FIRST);
    migration(
        migrations.path(),
        "002_reset.sh",
        &format!(
            "#!/bin/bash\n\
             {{ cat \"$1\"; echo; cat \"$2\"; echo; cat \"$3\"; echo; echo \"$4\"; echo \"$5\"; }} > {out}\n\
             echo \"pgpassword=$PGPASSWORD\" >> {out}\n\
             printf '%s\\n' \"$1\" \"$2\" \"$3\" > {files}\n\
             psql --host \"$4\" --port \"$5\" --username \"$(cat \"$1\")\" --dbname \"$(cat \"$2\")\" \
             -c \"insert into migration (migration_label) values ('reset')\"\n",
            out = out.display(),
            files = files.display()
        ),
    );
    let target = target(&db);

    let applied = apply_pending(&target, migrations.path()).await.unwrap();

    assert_eq!(applied, vec!["001_bootstrap.sql", "002_reset.sh"]);
    let expected = format!(
        "{}\n{}\nmonitoring\n{}\n{}\npgpassword={}\n",
        target.user, target.database, target.host, target.port, target.password
    );
    assert_eq!(fs::read_to_string(&out).unwrap(), expected);
    for file in fs::read_to_string(&files).unwrap().lines() {
        assert!(!Path::new(file).exists(), "{file} outlived its migration");
    }
}

async fn client(db: &TestDatabase) -> tokio_postgres::Client {
    let (client, connection) = tokio_postgres::connect(
        &format!(
            "host={} port={} user={} password={} dbname={}",
            db.config.host,
            db.config.port,
            db.config.database_user,
            db.config.database_password,
            db.config.database_name
        ),
        NoTls,
    )
    .await
    .unwrap();
    tokio::spawn(connection);
    client
}

/// A database migrated through 002, with nothing to apply after.
async fn migrated_through_002() -> (TestDatabase, TempDir, MigrationTarget) {
    let db = TestDatabase::new("ant-data-farm").await;
    let migrations = TempDir::new().unwrap();
    migration(migrations.path(), "001_bootstrap.sql", FIRST);
    migration(migrations.path(), "002_ant.sql", &table_migration("ant"));
    let target = target(&db);
    apply_pending(&target, migrations.path()).await.unwrap();
    (db, migrations, target)
}

/// Like beta's, whose 044 was recorded as 49: "the files above the highest number" were none of
/// the three after it, and each deploy applied nothing and called it done.
#[tokio::test]
#[traced_test]
async fn migrate_refuses_records_not_numbered_1_to_n() {
    let (db, migrations, target) = migrated_through_002().await;
    client(&db)
        .await
        .batch_execute("update migration set migration_seq = 49 where migration_label = 'ant'")
        .await
        .unwrap();
    migration(
        migrations.path(),
        "003_release.sql",
        &table_migration("release"),
    );

    let err = apply_pending(&target, migrations.path()).await.unwrap_err();

    assert!(format!("{err:#}").contains("1..2"), "{err:#}");
    assert_eq!(tables(&db).await, vec!["ant", "migration"]);
}

/// A failed insert spends a value of the sequence, and the next migration would be recorded one
/// past its number.
#[tokio::test]
#[traced_test]
async fn migrate_refuses_a_sequence_past_the_records() {
    let (db, migrations, target) = migrated_through_002().await;
    client(&db)
        .await
        .batch_execute("select nextval(pg_get_serial_sequence('migration', 'migration_seq'))")
        .await
        .unwrap();
    migration(
        migrations.path(),
        "003_release.sql",
        &table_migration("release"),
    );

    let err = apply_pending(&target, migrations.path()).await.unwrap_err();

    assert!(format!("{err:#}").contains("sequence"), "{err:#}");
    assert_eq!(tables(&db).await, vec!["ant", "migration"]);
}

/// The next migration is the one numbered after the last applied: a gap would leave one out.
#[tokio::test]
#[traced_test]
async fn migrate_refuses_files_that_skip_a_number() {
    let (db, migrations, target) = migrated_through_002().await;
    migration(
        migrations.path(),
        "004_release.sql",
        &table_migration("release"),
    );

    let err = apply_pending(&target, migrations.path()).await.unwrap_err();

    assert!(format!("{err:#}").contains("004_release.sql"), "{err:#}");
    assert_eq!(tables(&db).await, vec!["ant", "migration"]);
}

/// A migration that doesn't record itself leaves the records one short of the files, and the
/// next deploy would apply it again.
#[tokio::test]
#[traced_test]
async fn migrate_fails_a_migration_that_records_nothing() {
    let (_db, migrations, target) = migrated_through_002().await;
    migration(
        migrations.path(),
        "003_release.sql",
        "create table release (id int);",
    );

    let err = apply_pending(&target, migrations.path()).await.unwrap_err();

    assert!(format!("{err:#}").contains("003"), "{err:#}");
}

/// Every Postgres project's own migrations, applied to an empty database as a deploy applies
/// them, leave it recorded 1..N, N its last migration's number.
#[tokio::test]
#[traced_test]
async fn migrate_applies_every_postgres_projects_migrations() {
    let projects = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for project in ["ant-data-farm", "ant-archive-db", "ant-data-silo"] {
        let db = TestDatabase::new(project).await;
        let migrations = projects.join(project).join("migrations");

        let applied = apply_pending(&target(&db), &migrations).await;

        assert!(applied.is_ok(), "{project}: {:#}", applied.unwrap_err());
    }
}
