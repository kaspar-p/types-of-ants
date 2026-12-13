use ant_library_test::db::TestDatabase;
use http::StatusCode;
use tracing_test::traced_test;

use crate::fixture::{connect, PgDump, TestFixture, BACKUP_TOKEN, OTHER_TOKEN};

#[tokio::test]
#[traced_test]
async fn dump_returns_401_missing_token() {
    let fixture = TestFixture::new(PgDump::Real).await;

    let res = fixture.client.get("/dump").send().await;

    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn dump_returns_401_unknown_token() {
    let fixture = TestFixture::new(PgDump::Real).await;

    let res = fixture
        .client
        .get("/dump")
        .header("Authorization", "Bearer not-a-client")
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

/// A known client that isn't ant-backing-it-up gets no copy of the database.
#[tokio::test]
#[traced_test]
async fn dump_returns_403_client_not_allowed() {
    let fixture = TestFixture::new(PgDump::Real).await;

    let res = fixture
        .client
        .get("/dump")
        .header("Authorization", &format!("Bearer {OTHER_TOKEN}"))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

/// The dump restores, into another server, the database it was taken from.
#[tokio::test]
#[traced_test]
async fn dump_returns_200_database_dump() {
    let fixture = TestFixture::new(PgDump::Real).await;
    fixture
        .connect("typesofants")
        .await
        .batch_execute(
            "CREATE TABLE ant (ant_id int PRIMARY KEY, suggestion text NOT NULL);
             INSERT INTO ant VALUES (1, 'ants that dump'), (2, 'ants that restore');",
        )
        .await
        .unwrap();

    let res = fixture
        .client
        .get("/dump")
        .header("Authorization", &format!("Bearer {BACKUP_TOKEN}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let dump = res.bytes().await;
    assert_eq!(fixture.dumps("complete"), 1);
    assert_eq!(fixture.metrics.dump_bytes.get(), dump.len() as u64);

    let other = TestDatabase::new("ant-base-db").await;
    let dump_file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(dump_file.path(), &dump).unwrap();
    let restored = std::process::Command::new(other.binary_dir().join("psql"))
        .args(["--set", "ON_ERROR_STOP=1", "--quiet"])
        .args(["--host", &other.config.host])
        .args(["--port", &other.config.port.to_string()])
        .args(["--username", &other.config.database_user])
        .args(["--dbname", "postgres"])
        .arg("--file")
        .arg(dump_file.path())
        .env("PGPASSWORD", &other.config.database_password)
        .output()
        .unwrap();
    assert!(
        restored.status.success(),
        "{}",
        String::from_utf8_lossy(&restored.stderr)
    );

    let rows = connect(&other, "typesofants")
        .await
        .query("SELECT suggestion FROM ant ORDER BY ant_id", &[])
        .await
        .unwrap();
    let suggestions: Vec<String> = rows.iter().map(|r| r.get(0)).collect();
    assert_eq!(suggestions, vec!["ants that dump", "ants that restore"]);
}

/// The status is sent with the dump's first bytes. A pg_dump that fails after them breaks the
/// transfer, so the caller never takes a part of a dump for all of it.
#[tokio::test]
#[traced_test]
async fn dump_returns_200_broken_body_pg_dump_fails_partway() {
    let fixture = TestFixture::new(PgDump::Script(
        "echo 'CREATE TABLE ant (ant_id int);'\nsleep 0.2\necho 'pg_dump: error: lost the connection' >&2\nexit 1",
    ))
    .await;

    let res = fixture
        .client
        .get("/dump")
        .header("Authorization", &format!("Bearer {BACKUP_TOKEN}"))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.into_inner().bytes().await.is_err());
    // A 200 in the HTTP metrics, so the dump's own count says it failed.
    assert_eq!(fixture.dumps("failed"), 1);
    assert_eq!(fixture.dumps("complete"), 0);
}

#[tokio::test]
#[traced_test]
async fn dump_returns_500_pg_dump_fails_before_output() {
    let fixture = TestFixture::new(PgDump::Script(
        "echo 'pg_dump: error: aborting because of server version mismatch' >&2\nexit 1",
    ))
    .await;

    let res = fixture
        .client
        .get("/dump")
        .header("Authorization", &format!("Bearer {BACKUP_TOKEN}"))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(logs_contain("server version mismatch"));
    assert_eq!(fixture.dumps("failed"), 1);
}
