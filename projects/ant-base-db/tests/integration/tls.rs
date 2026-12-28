use std::{
    net::{IpAddr, Ipv4Addr},
    path::Path,
};

use ant_base_db::identity::{reload, Copies};
use ant_library::{
    identity,
    tls::{Files, PostgresClient},
};
use ant_library_test::{db::TestDatabase, tls_fixture::Ca};
use tempfile::TempDir;
use tokio_postgres::config::SslMode;

use crate::fixture::{connect, database};

const SERVER: &str = "service.test-db.prod";
const CLIENT: &str = "service.test-client.prod";

/// A Postgres serving TLS from the hand's copies in `copies`, with the image's pg_hba.conf.
async fn serving(copies: &Path) -> TestDatabase {
    TestDatabase::serving_tls("ant-base-db", copies).await
}

/// The database over TLS as `client`, requiring the server to be SERVER.
async fn connect_tls(
    db: &TestDatabase,
    client: &Path,
    password: &str,
) -> Result<tokio_postgres::Client, anyhow::Error> {
    let mut config = tokio_postgres::Config::new();
    config
        .host(SERVER)
        .hostaddr(IpAddr::V4(Ipv4Addr::LOCALHOST))
        .port(db.config.port)
        .user(&db.config.database_user)
        .password(password)
        .dbname(&db.config.database_name)
        .ssl_mode(SslMode::Require);
    let (client, connection) = config
        .connect(PostgresClient::new(Files::new(client)).connector()?)
        .await?;
    tokio::spawn(connection);
    Ok(client)
}

/// The hand's copies of the identity in `source`, made once.
fn copied(source: &Path) -> (Copies, TempDir) {
    let dir = TempDir::new().unwrap();
    let copies = Copies::new(Files::new(source), dir.path().to_path_buf(), None);
    copies.copy().unwrap();
    (copies, dir)
}

#[tokio::test]
async fn postgres_serves_the_identity_the_hand_copied_to_a_client_with_a_certificate() {
    let ca = Ca::new("test root");
    let source = ca.issue(SERVER);
    let (_copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;
    let client = ca.issue(CLIENT);

    let connection = connect_tls(&db, client.path(), &db.config.database_password)
        .await
        .unwrap();

    let row = connection
        .query_one(
            "select ssl, client_dn from pg_stat_ssl where pid = pg_backend_pid()",
            &[],
        )
        .await
        .unwrap();
    assert!(row.get::<_, bool>(0));
    assert_eq!(row.get::<_, String>(1), format!("/CN={CLIENT}"));
}

#[tokio::test]
async fn postgres_serves_a_renewed_identity_once_the_hand_copies_it_and_reloads() {
    let (old, new) = (Ca::new("old root"), Ca::new("new root"));
    let source = old.issue(SERVER);
    let (copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;
    new.issue_into(SERVER, source.path());
    let client = new.issue(CLIENT);
    assert!(
        connect_tls(&db, client.path(), &db.config.database_password)
            .await
            .is_err()
    );

    copies.copy().unwrap();
    reload(&database(&db)).await.unwrap();

    connect_tls(&db, client.path(), &db.config.database_password)
        .await
        .unwrap();
}

#[tokio::test]
async fn postgres_refuses_a_client_certificate_from_another_root() {
    let (ca, other) = (Ca::new("test root"), Ca::new("other root"));
    let source = ca.issue(SERVER);
    let (_copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;
    let client = other.issue(CLIENT);
    std::fs::copy(
        source.path().join(identity::ROOTS_FILE),
        client.path().join(identity::ROOTS_FILE),
    )
    .unwrap();

    assert!(
        connect_tls(&db, client.path(), &db.config.database_password)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn postgres_refuses_a_client_certificate_with_the_wrong_password() {
    let ca = Ca::new("test root");
    let source = ca.issue(SERVER);
    let (_copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;
    let client = ca.issue(CLIENT);

    assert!(connect_tls(&db, client.path(), "not the password")
        .await
        .is_err());
}

/// Until every client presents a certificate, a password alone still logs in without TLS.
#[tokio::test]
async fn postgres_admits_a_password_without_tls() {
    let ca = Ca::new("test root");
    let source = ca.issue(SERVER);
    let (_copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;

    let client = connect(&db, &db.config.database_name).await;

    let row = client
        .query_one(
            "select ssl from pg_stat_ssl where pid = pg_backend_pid()",
            &[],
        )
        .await
        .unwrap();
    assert!(!row.get::<_, bool>(0));
}

/// A test that changes its database's pg_hba.conf, as ant-zookeeper's analytics tests do, changes
/// only its own: the image's is what every database deploys with.
#[tokio::test]
async fn postgres_runs_its_own_copy_of_the_images_pg_hba() {
    let image = Path::new(env!("CARGO_MANIFEST_DIR")).join("pg_hba.conf");
    let db = TestDatabase::new("ant-base-db").await;
    let client = connect(&db, &db.config.database_name).await;

    let hba_file: String = client
        .query_one("select current_setting('hba_file')", &[])
        .await
        .unwrap()
        .get(0);

    assert_ne!(Path::new(&hba_file), image);
    assert_eq!(
        std::fs::read_to_string(&hba_file).unwrap(),
        std::fs::read_to_string(&image).unwrap()
    );
}
