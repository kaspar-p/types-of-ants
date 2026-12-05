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

/// The database to migrate, with secret files like a host's credstore holds them.
fn target(db: &TestDatabase, secrets: &Path) -> MigrationTarget {
    let file = |name: &str, value: &str| {
        let path = secrets.join(format!("{name}.secret"));
        fs::write(&path, value).unwrap();
        path
    };
    MigrationTarget {
        host: db.config.host.clone(),
        port: db.config.port,
        database: db.config.database_name.clone(),
        user: db.config.database_user.clone(),
        password: db.config.database_password.clone(),
        user_file: file("user", &db.config.database_user),
        database_file: file("database", &db.config.database_name),
        monitoring_password_file: file("monitoring_password", "monitoring"),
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
    let (migrations, secrets) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    migration(migrations.path(), "001_bootstrap.sql", FIRST);
    migration(migrations.path(), "002_ant.sql", &table_migration("ant"));
    let target = target(&db, secrets.path());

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
    let (migrations, secrets) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    migration(migrations.path(), "001_bootstrap.sql", FIRST);
    let target = target(&db, secrets.path());
    apply_pending(&target, migrations.path()).await.unwrap();

    let applied = apply_pending(&target, migrations.path()).await.unwrap();

    assert!(applied.is_empty());
}

/// A failed migration stops the step: the ones after it would build on it.
#[tokio::test]
#[traced_test]
async fn migrate_stops_at_a_failing_migration() {
    let db = TestDatabase::new("ant-data-farm").await;
    let (migrations, secrets) = (TempDir::new().unwrap(), TempDir::new().unwrap());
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

    let result = apply_pending(&target(&db, secrets.path()), migrations.path()).await;

    let err = format!("{:#}", result.unwrap_err());
    assert!(err.contains("002_broken.sql"), "{err}");
    assert_eq!(tables(&db).await, vec!["migration"]);
}

/// Shell migrations, like resetting the monitoring user's password, get what scripts/migrate.sh
/// gave them: the user, database and monitoring password files, the host and port, and
/// PGPASSWORD.
#[tokio::test]
#[traced_test]
async fn migrate_runs_shell_migrations_with_the_secret_files() {
    let db = TestDatabase::new("ant-data-farm").await;
    let (migrations, secrets) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let out = secrets.path().join("out");
    migration(migrations.path(), "001_bootstrap.sql", FIRST);
    migration(
        migrations.path(),
        "002_reset.sh",
        &format!(
            "#!/bin/bash\nprintf '%s\\n' \"$@\" > {out}\necho \"pgpassword=$PGPASSWORD\" >> {out}\n",
            out = out.display()
        ),
    );
    let target = target(&db, secrets.path());

    let applied = apply_pending(&target, migrations.path()).await.unwrap();

    assert_eq!(applied, vec!["001_bootstrap.sql", "002_reset.sh"]);
    let expected = format!(
        "{}\n{}\n{}\n{}\n{}\npgpassword={}\n",
        target.user_file.display(),
        target.database_file.display(),
        target.monitoring_password_file.display(),
        target.host,
        target.port,
        target.password
    );
    assert_eq!(fs::read_to_string(&out).unwrap(), expected);
}
