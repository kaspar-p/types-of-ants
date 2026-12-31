use std::{
    net::{IpAddr, Ipv4Addr},
    path::Path,
};

use ant_base_db::{
    admin::admit_zookeeper,
    identity::{reload, Copies},
};
use ant_library::{
    identity,
    tls::{self, Files, PostgresClient},
};
use ant_library_test::{db::TestDatabase, tls_fixture::Ca};
use tempfile::TempDir;
use tokio_postgres::{config::SslMode, NoTls};

use crate::fixture::{connect, database};

const SERVER: &str = "service.test-db.prod";
const CLIENT: &str = "service.test-client.prod";

/// A Postgres serving TLS from the hand's copies in `copies`, with the image's pg_hba.conf.
async fn serving(copies: &Path) -> TestDatabase {
    TestDatabase::serving_tls("ant-base-db", copies).await
}

/// The database over TCP as `user`, with `password`, presenting the identity in `client` over
/// TLS if there's one, requiring the server to be SERVER.
async fn connect_tcp(
    db: &TestDatabase,
    client: Option<&Path>,
    user: &str,
    password: Option<&str>,
) -> Result<tokio_postgres::Client, anyhow::Error> {
    let mut config = tokio_postgres::Config::new();
    config
        .host(SERVER)
        .hostaddr(IpAddr::V4(Ipv4Addr::LOCALHOST))
        .port(db.config.port)
        .user(user)
        .dbname(&db.config.database_name);
    if let Some(password) = password {
        config.password(password);
    }
    let client = match client {
        Some(client) => {
            config.ssl_mode(SslMode::Require);
            let (client, connection) = config
                .connect(PostgresClient::new(Files::new(client)).connector()?)
                .await?;
            tokio::spawn(connection);
            client
        }
        None => {
            let (client, connection) = config.connect(NoTls).await?;
            tokio::spawn(connection);
            client
        }
    };
    Ok(client)
}

/// The database over TLS as the role `client`'s certificate names, without a password.
async fn connect_tls(
    db: &TestDatabase,
    client: &Path,
) -> Result<tokio_postgres::Client, anyhow::Error> {
    let name = Files::new(client).name()?;
    connect_tcp(db, Some(client), &name, None).await
}

/// The hand's copies of the identity in `source`, made once.
fn copied(source: &Path) -> (Copies, TempDir) {
    let dir = TempDir::new().unwrap();
    let copies = Copies::new(Files::new(source), dir.path().to_path_buf(), None);
    copies.copy().unwrap();
    (copies, dir)
}

#[tokio::test]
async fn postgres_logs_in_a_client_as_the_role_its_certificate_names() {
    let ca = Ca::new("test root");
    let source = ca.issue(SERVER);
    let (_copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;
    db.admit(CLIENT).await;
    let client = ca.issue(CLIENT);

    let connection = connect_tls(&db, client.path()).await.unwrap();

    let row = connection
        .query_one(
            "select ssl, client_dn, current_user::text from pg_stat_ssl
             where pid = pg_backend_pid()",
            &[],
        )
        .await
        .unwrap();
    assert!(row.get::<_, bool>(0));
    assert_eq!(row.get::<_, String>(1), format!("/CN={CLIENT}"));
    assert_eq!(row.get::<_, String>(2), CLIENT);
}

#[tokio::test]
async fn postgres_serves_a_renewed_identity_once_the_hand_copies_it_and_reloads() {
    let (old, new) = (Ca::new("old root"), Ca::new("new root"));
    // As on a host: spiffe-helper writes the files, ant-identity publishes them.
    let issued = old.issue(SERVER);
    let source = TempDir::new().unwrap();
    tls::publish(issued.path(), source.path()).unwrap();
    let (copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;
    db.admit(CLIENT).await;
    new.issue_into(SERVER, issued.path());
    tls::publish(issued.path(), source.path()).unwrap();
    let client = new.issue(CLIENT);
    assert!(connect_tls(&db, client.path()).await.is_err());

    copies.copy().unwrap();
    reload(&database(&db)).await.unwrap();

    connect_tls(&db, client.path()).await.unwrap();
}

#[tokio::test]
async fn postgres_refuses_a_client_certificate_from_another_root() {
    let (ca, other) = (Ca::new("test root"), Ca::new("other root"));
    let source = ca.issue(SERVER);
    let (_copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;
    db.admit(CLIENT).await;
    let client = other.issue(CLIENT);
    std::fs::copy(
        source.path().join(identity::ROOTS_FILE),
        client.path().join(identity::ROOTS_FILE),
    )
    .unwrap();

    assert!(connect_tls(&db, client.path()).await.is_err());
}

/// A certificate logs in only as the role it names: ant-who-tweets' isn't ant-on-the-web's, nor
/// the owner's, whatever password it brings.
#[tokio::test]
async fn postgres_refuses_a_client_certificate_logging_in_as_another_role() {
    let ca = Ca::new("test root");
    let source = ca.issue(SERVER);
    let (_copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;
    db.admit("service.other-client.prod").await;
    let client = ca.issue(CLIENT);

    for user in ["service.other-client.prod", &db.config.database_user] {
        assert!(connect_tcp(
            &db,
            Some(client.path()),
            user,
            Some(&db.config.database_password)
        )
        .await
        .is_err());
    }
}

/// A role a certificate names, but which the database doesn't have, like a caller taken out of
/// tls.callers, doesn't log in.
#[tokio::test]
async fn postgres_refuses_a_client_certificate_without_its_role() {
    let ca = Ca::new("test root");
    let source = ca.issue(SERVER);
    let (_copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;
    let client = ca.issue(CLIENT);

    assert!(connect_tls(&db, client.path()).await.is_err());
}

/// Over TCP only a certificate logs in: a password alone doesn't.
#[tokio::test]
async fn postgres_refuses_a_password_without_tls() {
    let ca = Ca::new("test root");
    let source = ca.issue(SERVER);
    let (_copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;
    let password = Some(db.config.database_password.as_str());

    assert!(
        connect_tcp(&db, None, &db.config.database_user, password)
            .await
            .is_err()
    );
}

/// The unix socket lets anyone in the container in, as the hand and ant-notary come in: only
/// what shares the database's host reaches it.
#[tokio::test]
async fn postgres_admits_the_unix_socket() {
    let ca = Ca::new("test root");
    let source = ca.issue(SERVER);
    let (_copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;

    let client = connect(&db, &db.config.database_name).await;

    let row = client
        .query_one("select inet_client_addr() is null", &[])
        .await
        .unwrap();
    assert!(row.get::<_, bool>(0));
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

/// ant-zookeeper logs in by its certificate and migrates as the database's owner, from the start
/// of a database the hand looks after, a new one included.
#[tokio::test]
async fn postgres_logs_in_ant_zookeeper_as_the_owner_once_the_hand_admits_it() {
    let ca = Ca::new("test root");
    let source = ca.issue(SERVER);
    let (_copies, dir) = copied(source.path());
    let db = serving(dir.path()).await;
    let database = database(&db);
    admit_zookeeper(&database).await.unwrap();
    admit_zookeeper(&database).await.unwrap();
    let zookeeper = ca.issue(&identity::zookeeper_name());

    let client = connect_tls(&db, zookeeper.path()).await.unwrap();
    client
        .batch_execute(&format!(
            "set role \"{}\"; create table migrated (id int);",
            database.user
        ))
        .await
        .unwrap();

    let owner: String = client
        .query_one(
            "select tableowner::text from pg_tables where tablename = 'migrated'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(owner, database.user);
}
