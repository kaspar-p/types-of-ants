use std::sync::Arc;

use ant_library::sd::{
    pg::PostgresManager, reader::ServiceDiscovery, writer::ServiceDiscoveryWriter, Role,
};
use ant_library_test::{consul_fixture::ConsulFixture, db::TestDatabase};
use postgresql_embedded::Settings;
use tokio_postgres::NoTls;
use tracing_test::traced_test;

#[tokio::test]
#[traced_test]
async fn pool_recycles_on_endpoint_change() {
    let db1 = TestDatabase::with_settings(
        "ant-data-farm",
        Settings {
            host: "127.0.0.1".to_string(),
            password: "password1".to_string(),
            ..Default::default()
        },
    )
    .await;
    let db2 = TestDatabase::with_settings(
        "ant-data-farm",
        Settings {
            host: "127.0.0.1".to_string(),
            password: "password1".to_string(),
            ..Default::default()
        },
    )
    .await;

    assert_eq!(db1.config.database_name, db2.config.database_name);
    assert_eq!(db1.config.database_user, db2.config.database_user);
    assert_eq!(db1.config.database_password, db2.config.database_password);
    assert_ne!(db1.config.port, db2.config.port);

    let consul = ConsulFixture::new().await;

    // On a node of its own, as the database's host is: the test Consul agent's own node is
    // test-node1, and its anti-entropy would drop a service registered on it from outside.
    {
        ServiceDiscoveryWriter::new(consul.port())
            .register_remote_service(
                "ant-data-farm",
                "db-node",
                "127.0.0.1",
                db1.config.port,
                Role::Prod,
            )
            .await
            .unwrap();
    }

    let sd = Arc::new(ServiceDiscovery::new(consul.port(), Role::Prod));
    let manager = PostgresManager::new_dynamic(
        sd.clone(),
        "ant-data-farm",
        db1.config.database_name.clone(),
        db1.config.database_user.clone(),
        db1.config.database_password.clone(),
    );

    let pool = bb8::Pool::builder()
        .max_size(2)
        .build(manager)
        .await
        .unwrap();

    // Connections go to pg1
    let conn = pool.get().await.unwrap();
    conn.query_one("SELECT 1", &[]).await.unwrap();
    assert_eq!(conn.port, db1.config.port);

    // Remove db1 from connection list
    {
        drop(db1);
    }

    // Switch endpoint to db2
    {
        ServiceDiscoveryWriter::new(consul.port())
            .register_remote_service(
                "ant-data-farm",
                "db-node",
                "127.0.0.1",
                db2.config.port,
                Role::Prod,
            )
            .await
            .unwrap();
    }

    // is_valid rejects idle conns, pool creates fresh connection to pg2
    let conn = pool.get().await.unwrap();
    conn.query_one("SELECT 1", &[]).await.unwrap();
    assert_eq!(conn.port, db2.config.port);
}

/// Tests run on the Postgres every database runs in production, the one pgautoupgrade's image
/// installs: a query newer than production's version passes the tests and breaks in production.
#[tokio::test]
#[traced_test]
async fn test_database_runs_postgres_18_7() {
    let db = TestDatabase::new("ant-data-farm").await;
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

    let version: String = client
        .query_one("show server_version", &[])
        .await
        .unwrap()
        .get(0);

    assert_eq!(version, "18.7");
}

/// A request after a quiet spell finds a connection already open and migrated, instead of waiting
/// for one to connect and log in.
#[tokio::test]
#[traced_test]
async fn pool_opens_its_idle_connections_after_migrations_before_any_request() {
    let db = TestDatabase::new("ant-data-farm").await;
    let pool = ant_library::db::database_connection(&db.config)
        .await
        .unwrap();
    let opened = pool.state().statistics.connections_created;

    for _ in 0..50 {
        if pool.state().idle_connections >= ant_library::db::MIN_IDLE_CONNECTIONS {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(pool.state().idle_connections >= ant_library::db::MIN_IDLE_CONNECTIONS);

    // Each sees what migrations made, which a connection opened before them wouldn't.
    let mut held = vec![];
    for _ in 0..ant_library::db::MIN_IDLE_CONNECTIONS {
        let con = pool.get().await.unwrap();
        con.query_one("select count(*) from ant_release", &[])
            .await
            .unwrap();
        held.push(con);
    }
    assert_eq!(pool.state().statistics.connections_created, opened);
}
