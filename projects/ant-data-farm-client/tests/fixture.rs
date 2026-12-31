use ant_library::db::{database_connection, DatabaseConfig};
use anyhow::Context;
use rstest::fixture;
use std::{path::PathBuf, process::Command};
use testcontainers::{
    core::{client::docker_client_instance, Mount},
    runners::AsyncRunner,
    ContainerAsync, ContainerRequest, GenericImage, ImageExt,
};
use tracing::debug;

#[fixture]
#[once]
pub fn logging() -> () {
    unsafe { std::env::set_var("RUST_LOG", "ant_data_farm=debug,glimmer=debug") };
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .init();
}

pub struct TestFixture {
    image: ContainerRequest<GenericImage>,
}

impl TestFixture {
    /// The database, migrated as a deploy migrates it: its image has no migrations.
    pub async fn start(self) -> ContainerAsync<GenericImage> {
        let container = self.image.start().await.unwrap();
        let port = container.get_host_port_ipv4(5432).await.unwrap();
        database_connection(&DatabaseConfig {
            port,
            host: "localhost".to_string(),
            database_name: "typesofants".to_string(),
            database_user: "test".to_string(),
            database_password: "test".to_string(),
            migration_dirs: vec![PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("ant-data-farm")
                .join("migrations")],
        })
        .await
        .expect("migrated the database");
        container
    }
}

#[must_use]
pub async fn test_fixture(tag: &str, override_port: Option<u16>) -> TestFixture {
    let cwd =
        PathBuf::from(dotenv::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR present!"));
    println!("{}", cwd.display());

    which::which("docker")
        .context("docker must be installed!")
        .unwrap();

    // ant-data-farm is built FROM ant-base-db, a local image, as its `make release` builds it.
    let base = Command::new("make")
        .arg("-C")
        .arg(cwd.join("..").join("ant-base-db"))
        .arg("image")
        .output()
        .expect("Running make for ant-base-db worked!");
    if !base.status.success() {
        eprintln!("stderr: {}", String::from_utf8(base.stderr).unwrap());
        panic!("Unable to build ant-base-db");
    }

    // Build the test images in the repository
    let output = Command::new("docker")
        .arg("build")
        .arg("--file")
        .arg(cwd.join("..").join("ant-data-farm").join("Dockerfile"))
        .arg("--force-rm")
        .arg("--tag")
        .arg(format!("ant-data-farm-test:{}", tag))
        .arg(cwd.join("..").join("ant-data-farm"))
        .output()
        .expect("Building the ant-data-farm docker image worked!");
    debug!("Built docker image!");
    if !output.status.success() {
        eprintln!("stderr: {}", String::from_utf8(output.stderr).unwrap());
        panic!("Unable to build ant-data-farm:{}", tag);
    }

    let mut image = GenericImage::new("ant-data-farm-test", tag)
        .with_wait_for(testcontainers::core::WaitFor::message_on_stdout(
            "database system is ready to accept connections",
        ))
        .with_env_var("PGDATA", "/var/lib/postgresql/data")
        .with_env_var("POSTGRES_DB", "typesofants")
        .with_env_var("POSTGRES_PASSWORD", "test")
        .with_env_var("POSTGRES_USER", "test")
        // The secrets the database's compose file gives it, which its shell migrations read.
        .with_mount(Mount::bind_mount(
            cwd.join("tests")
                .join("test-secrets")
                .to_string_lossy()
                .into_owned(),
            "/run/secrets",
        ));

    if let Some(port) = override_port {
        image = image.with_mapped_port(port, testcontainers::core::ContainerPort::Tcp(5432));
    }

    let _docker = docker_client_instance().await.unwrap();

    TestFixture { image }
}
