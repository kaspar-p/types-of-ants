use ant_host_agent::routes::service::{
    BounceServiceRequest, EnableServiceRequest, GetServiceResponse, InstallServiceRequest,
};
use assertables::assert_contains;
use hyper::StatusCode;
use reqwest::multipart::Form;
use serde_json::json;
use stdext::function_name;
use tokio::test;
use tracing_test::traced_test;

use ant_host_agent::systemd::{Systemd, SLICE_NAME};

use crate::fixture::{TestFixture, Unit};

#[test]
#[traced_test]
async fn service_installation_fails_invalid_inputs() {
    let fixture = TestFixture::new(function_name!()).await;

    {
        let req = InstallServiceRequest {
            service_id: "bad-proj1".to_string(),
            version: "v1".to_string(),
        };

        let response = fixture
            .client
            .post("/service/service-installation")
            .json(&req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    {
        let req = InstallServiceRequest {
            service_id: "proj1".to_string(),
            version: "bad-v1".to_string(),
        };

        let response = fixture
            .client
            .post("/service/service-installation")
            .json(&req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
}

#[test]
#[traced_test]
async fn service_registration_plus_installation_smoke() {
    let fixture = TestFixture::new(function_name!()).await;

    // register
    {
        let file = fixture.make_tarfile_fixture("deployment.proj1.v1");

        let req = Form::new().file("file", file.path()).await.unwrap();

        let response = fixture
            .client
            .post("/service/service-registration")
            .header("X-Ant-Service-Id", "proj1")
            .header("X-Ant-Version", "v1")
            .multipart(req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::OK);

        assert!(std::fs::exists(
            fixture
                .test_root_dir
                .join("fs")
                .join("deployment.proj1.v1.tar.gz")
        )
        .unwrap())
    }

    // install
    {
        let req = InstallServiceRequest {
            service_id: "proj1".to_string(),
            version: "v1".to_string(),
        };

        let response = fixture
            .client
            .post("/service/service-installation")
            .json(&req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let dir = fixture
            .test_root_dir
            .join("service")
            .join("proj1")
            .join("v1.1");
        assert!(std::fs::exists(dir.join("ant-host-agent")).unwrap());
        assert!(std::fs::exists(dir.join(".env")).unwrap());
    }
}

#[test]
#[traced_test]
async fn get_service_returns_200_not_installed() {
    let fixture = TestFixture::new(function_name!()).await;

    let response = fixture
        .client
        .get("/service/service?service_id=proj1")
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let body: GetServiceResponse = response.json().await;
    assert!(body.service.is_none());
}

#[test]
#[traced_test]
async fn get_service_returns_200_installed() {
    let fixture = TestFixture::new(function_name!()).await;

    let version = "523-1718234567-abc1234";
    let version_dir = fixture
        .test_root_dir
        .join("service")
        .join("proj1")
        .join(format!("{version}.1"));

    std::fs::create_dir_all(&version_dir).unwrap();
    std::fs::write(version_dir.join("VERSION"), version).unwrap();

    let current = fixture
        .test_root_dir
        .join("service")
        .join("proj1")
        .join("current");
    std::os::unix::fs::symlink(&version_dir, &current).unwrap();

    let response = fixture
        .client
        .get("/service/service?service_id=proj1")
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let body: GetServiceResponse = response.json().await;
    assert_eq!(body.service.unwrap().version, version);
}

#[test]
#[traced_test]
async fn service_registration_plus_installation_docker_smoke() {
    let fixture = TestFixture::new(function_name!()).await;

    // register
    {
        let file = fixture.make_tarfile_fixture("deployment.docker-proj1.v1");

        let req = Form::new().file("file", file.path()).await.unwrap();

        let response = fixture
            .client
            .post("/service/service-registration")
            .header("X-Ant-Service-Id", "docker-proj1")
            .header("X-Ant-Version", "v1")
            .multipart(req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::OK);

        assert!(std::fs::exists(
            fixture
                .test_root_dir
                .join("fs")
                .join("deployment.docker-proj1.v1.tar.gz")
        )
        .unwrap())
    }

    // install
    {
        let req = InstallServiceRequest {
            service_id: "docker-proj1".to_string(),
            version: "v1".to_string(),
        };

        let response = fixture
            .client
            .post("/service/service-installation")
            .json(&req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::OK);

        let dir = fixture
            .test_root_dir
            .join("service")
            .join("docker-proj1")
            .join("v1.1");
        assert!(std::fs::exists(dir.join("docker-compose.yml")).unwrap());
        assert!(std::fs::exists(dir.join(".env")).unwrap());
    }
}

#[test]
#[traced_test]
async fn service_install_replaces_from_env_file_and_keeps_unknown_variables() {
    let fixture = TestFixture::new(function_name!()).await;

    // register
    {
        let file =
            fixture.make_tarfile_fixture("test-replaces-from-env-file-and-keeps-unknown-variables");

        let req = Form::new().file("file", file.path()).await.unwrap();

        let response = fixture
            .client
            .post("/service/service-registration")
            .header("X-Ant-Service-Id", "ant-host-agent")
            .header("X-Ant-Version", "v8")
            .multipart(req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::OK);

        assert!(std::fs::exists(
            fixture
                .test_root_dir
                .join("fs")
                .join("deployment.ant-host-agent.v8.tar.gz")
        )
        .unwrap())
    }

    // install
    {
        let req = InstallServiceRequest {
            service_id: "ant-host-agent".to_string(),
            version: "v8".to_string(),
        };

        let response = fixture
            .client
            .post("/service/service-installation")
            .json(&req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let dir = fixture
            .test_root_dir
            .join("service")
            .join("ant-host-agent")
            .join("v8.1");
        assert!(std::fs::exists(dir.join("ant-host-agent")).unwrap());
        assert!(std::fs::exists(dir.join("run.sh")).unwrap());
        assert!(std::fs::exists(dir.join(".env")).unwrap());

        let systemd_unit_content = std::fs::read_to_string(dir.join("run.sh")).unwrap();
        assert_contains!(
            systemd_unit_content,
            r#"./program --fake-data-directory "$PERSIST_DIR/fs""#
        );
    }
}

#[test]
#[traced_test]
async fn service_install_returns_200_with_same_destination_version() {
    let fixture = TestFixture::new(function_name!()).await;

    // register
    {
        let file = fixture.make_tarfile_fixture("deployment.proj1.v1");

        let req = Form::new().file("file", file.path()).await.unwrap();

        let response = fixture
            .client
            .post("/service/service-registration")
            .header("X-Ant-Service-Id", "ant-host-agent")
            .header("X-Ant-Version", "v8")
            .multipart(req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::OK);

        assert!(std::fs::exists(
            fixture
                .test_root_dir
                .join("fs")
                .join("deployment.ant-host-agent.v8.tar.gz")
        )
        .unwrap())
    }

    // install v8 (first attempt, so .1)
    {
        let req = InstallServiceRequest {
            service_id: "ant-host-agent".to_string(),
            version: "v8".to_string(),
        };

        let response = fixture
            .client
            .post("/service/service-installation")
            .json(&req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let dir = fixture
            .test_root_dir
            .join("service")
            .join("ant-host-agent")
            .join("v8.1");
        assert!(std::fs::exists(dir.join("ant-host-agent")).unwrap());
        assert!(std::fs::exists(dir.join(".env")).unwrap());

        assert!(std::fs::exists(dir.join("config.json")).unwrap());
        let config: serde_json::Value =
            serde_json::from_reader(std::fs::File::open(dir.join("config.json")).unwrap()).unwrap();
        assert_eq!(config, json!({ "type": "normal" }));
    }

    // register different project as same version
    {
        let file = fixture.make_tarfile_fixture("deployment.proj1.v1-different");

        let req = Form::new().file("file", file.path()).await.unwrap();

        let response = fixture
            .client
            .post("/service/service-registration")
            .header("X-Ant-Service-Id", "ant-host-agent")
            .header("X-Ant-Version", "v8")
            .multipart(req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::OK);

        assert!(std::fs::exists(
            fixture
                .test_root_dir
                .join("fs")
                .join("deployment.ant-host-agent.v8.tar.gz")
        )
        .unwrap())
    }

    // install v8 (second attempt, so .2)
    {
        let req = InstallServiceRequest {
            service_id: "ant-host-agent".to_string(),
            version: "v8".to_string(),
        };

        let response = fixture
            .client
            .post("/service/service-installation")
            .json(&req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let dir = fixture
            .test_root_dir
            .join("service")
            .join("ant-host-agent")
            .join("v8.2");
        assert!(std::fs::exists(dir.join("ant-host-agent")).unwrap());
        assert!(std::fs::exists(dir.join(".env")).unwrap());

        assert!(std::fs::exists(dir.join("config.json")).unwrap());
        let config: serde_json::Value =
            serde_json::from_reader(std::fs::File::open(dir.join("config.json")).unwrap()).unwrap();
        assert_eq!(config, json!({ "type": "different" }))
    }
}

#[test]
#[traced_test]
/// Every install is versioned, and switched to through `current`: a deployment still carrying the
/// retired `"deployment": { "versioned": false }` installs like any other.
async fn service_installation_returns_200_retired_versioned_false() {
    let fixture = TestFixture::new(function_name!()).await;

    // register
    {
        let file = fixture.make_tarfile_fixture("deployment.proj1.v1.global");

        let req = Form::new().file("file", file.path()).await.unwrap();

        let response = fixture
            .client
            .post("/service/service-registration")
            .header("X-Ant-Service-Id", "proj1")
            .header("X-Ant-Version", "v1")
            .multipart(req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::OK);

        assert!(std::fs::exists(
            fixture
                .test_root_dir
                .join("fs")
                .join("deployment.proj1.v1.tar.gz")
        )
        .unwrap())
    }

    // install
    {
        let req = InstallServiceRequest {
            service_id: "proj1".to_string(),
            version: "v1".to_string(),
        };

        let response = fixture
            .client
            .post("/service/service-installation")
            .json(&req)
            .send()
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let dir = fixture
            .test_root_dir
            .join("service")
            .join("proj1")
            .join("v1.1");
        assert!(std::fs::exists(dir.join("ant-host-agent")).unwrap());
        assert!(std::fs::exists(dir.join(".env")).unwrap());
    }
}

#[test]
#[traced_test]
async fn service_registration_returns_400_path_traversal_version() {
    let fixture = TestFixture::new(function_name!()).await;

    // The version becomes part of the archive file name, so with this directory present
    // "deployment.proj1.v1/../../escaped.tar.gz" would resolve outside the archive directory.
    std::fs::create_dir_all(fixture.test_root_dir.join("fs").join("deployment.proj1.v1")).unwrap();

    let file = fixture.make_tarfile_fixture("deployment.proj1.v1");
    let req = Form::new().file("file", file.path()).await.unwrap();

    let response = fixture
        .client
        .post("/service/service-registration")
        .header("X-Ant-Service-Id", "proj1")
        .header("X-Ant-Version", "v1/../../escaped")
        .multipart(req)
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(!std::fs::exists(fixture.test_root_dir.join("escaped.tar.gz")).unwrap());
}

#[test]
#[traced_test]
async fn service_registration_returns_400_path_traversal_service_id() {
    let fixture = TestFixture::new(function_name!()).await;

    std::fs::create_dir_all(fixture.test_root_dir.join("fs").join("deployment.x")).unwrap();

    let file = fixture.make_tarfile_fixture("deployment.proj1.v1");
    let req = Form::new().file("file", file.path()).await.unwrap();

    let response = fixture
        .client
        .post("/service/service-registration")
        .header("X-Ant-Service-Id", "x/../../escaped")
        .header("X-Ant-Version", "v1")
        .multipart(req)
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(!std::fs::exists(fixture.test_root_dir.join("escaped.v1.tar.gz")).unwrap());
}

#[test]
#[traced_test]
async fn service_installation_returns_400_path_traversal_service_id() {
    let fixture = TestFixture::new(function_name!()).await;

    // Place the archive where "deployment.../escaped.v1.tar.gz" resolves, so the only thing
    // stopping an install into "service/../escaped" is validation.
    let archive_dir = fixture.test_root_dir.join("fs").join("deployment...");
    std::fs::create_dir_all(&archive_dir).unwrap();
    let file = fixture.make_tarfile_fixture("deployment.proj1.v1");
    std::fs::copy(file.path(), archive_dir.join("escaped.v1.tar.gz")).unwrap();

    let req = InstallServiceRequest {
        service_id: "../escaped".to_string(),
        version: "v1".to_string(),
    };

    let response = fixture
        .client
        .post("/service/service-installation")
        .json(&req)
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(!std::fs::exists(fixture.test_root_dir.join("escaped")).unwrap());
}

#[test]
#[traced_test]
async fn get_service_returns_400_path_traversal_service_id() {
    let fixture = TestFixture::new(function_name!()).await;

    let response = fixture
        .client
        .get("/service/service?service_id=../proj1")
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[test]
#[traced_test]
async fn enable_service_returns_400_path_traversal_service_id() {
    let fixture = TestFixture::new(function_name!()).await;

    // An installation where "service/../escaped" resolves, so the only thing stopping the
    // "current" symlink and systemd unit from being written is validation.
    std::fs::create_dir_all(fixture.test_root_dir.join("escaped").join("v1.1")).unwrap();

    let req = EnableServiceRequest {
        service_id: "../escaped".to_string(),
        version: "v1".to_string(),
    };

    let response = fixture
        .client
        .post("/service/service")
        .json(&req)
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(
        std::fs::symlink_metadata(fixture.test_root_dir.join("escaped").join("current")).is_err()
    );
}

/// systemd keeps reporting a failed unit, with its unit file gone, until it's reset: the
/// dashboards would count a removed service as failed for good.
#[test]
#[traced_test]
async fn disable_service_returns_200_forgets_a_failed_unit() {
    let fixture = TestFixture::new(function_name!()).await;
    fixture.systemd.fail("ant-zoo-storage.service");

    let response = fixture
        .client
        .delete("/service/service")
        .json(&json!({ "service_id": "ant-zoo-storage" }))
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(fixture.systemd.unit("ant-zoo-storage.service"), None);
}

/// Registers and installs proj1 at `version`, ready to enable.
async fn install(fixture: &TestFixture, version: &str) {
    install_archive(fixture, "deployment.proj1.v1", version).await
}

/// proj1 as a webservice: it serves from systemd's socket on [`PORT`] and reports ready.
async fn install_webservice(fixture: &TestFixture, version: &str) {
    install_archive(fixture, "deployment.proj1.v1.webservice", version).await
}

/// The primary port of deployment.proj1.v1.webservice.
const PORT: u16 = 4000;

async fn install_archive(fixture: &TestFixture, archive: &str, version: &str) {
    let file = fixture.make_tarfile_fixture(archive);
    let response = fixture
        .client
        .post("/service/service-registration")
        .header("X-Ant-Service-Id", "proj1")
        .header("X-Ant-Version", version)
        .multipart(Form::new().file("file", file.path()).await.unwrap())
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let response = fixture
        .client
        .post("/service/service-installation")
        .json(&InstallServiceRequest {
            service_id: "proj1".to_string(),
            version: version.to_string(),
        })
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
}

async fn enable(fixture: &TestFixture, version: &str) -> StatusCode {
    fixture
        .client
        .post("/service/service")
        .json(&EnableServiceRequest {
            service_id: "proj1".to_string(),
            version: version.to_string(),
        })
        .send()
        .await
        .status()
}

/// Where proj1's `link` points, by installation name, none without one.
fn linked(fixture: &TestFixture, link: &str) -> Option<String> {
    let path = fixture
        .test_root_dir
        .join("service")
        .join("proj1")
        .join(link);
    std::fs::canonicalize(path)
        .ok()
        .map(|target| target.file_name().unwrap().to_string_lossy().to_string())
}

/// proj1's unit, running `installation`.
fn running(installation: &str) -> Option<Unit> {
    Some(Unit {
        enabled: true,
        loaded: true,
        active: "active".to_string(),
        running: Some(installation.to_string()),
    })
}

#[test]
#[traced_test]
async fn enable_service_returns_200_switches_current() {
    let fixture = TestFixture::new(function_name!()).await;
    install(&fixture, "v1").await;
    install(&fixture, "v2").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    assert_eq!(enable(&fixture, "v2").await, StatusCode::OK);

    assert_eq!(linked(&fixture, "current").as_deref(), Some("v2.1"));
    assert_eq!(linked(&fixture, "previous").as_deref(), Some("v1.1"));
    assert_eq!(fixture.systemd.unit("proj1.service"), running("v2.1"));
}

/// proj1 as a Docker project, its containers in its Compose project.
async fn install_docker(fixture: &TestFixture, version: &str) {
    install_archive(fixture, "deployment.proj1.v1.docker", version).await
}

/// A database whose version changes only its hand or its migrations keeps running: its units are
/// the same, so Compose recreates only the containers that changed, and the unit's process, the
/// version before's `compose up`, is left alone.
#[test]
#[traced_test]
async fn enable_service_returns_200_leaves_a_docker_projects_unit_running_when_its_units_are_the_same(
) {
    let fixture = TestFixture::new(function_name!()).await;
    install_docker(&fixture, "v1").await;
    install_docker(&fixture, "v2").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    assert_eq!(enable(&fixture, "v2").await, StatusCode::OK);

    assert_eq!(linked(&fixture, "current").as_deref(), Some("v2.1"));
    assert_eq!(fixture.systemd.unit("proj1.service"), running("v1.1"));
    assert_eq!(fixture.compose.brought_up("proj1").as_deref(), Some("v2.1"));
}

/// A version whose containers don't come up healthy goes back to the version before's containers,
/// and `current` to its installation.
#[test]
#[traced_test]
async fn enable_service_returns_422_brings_the_version_before_up_when_a_docker_version_fails() {
    let fixture = TestFixture::new(function_name!()).await;
    install_docker(&fixture, "v1").await;
    install_docker(&fixture, "v2").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);
    fixture.compose.fail("v2.1");

    assert_eq!(
        enable(&fixture, "v2").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    assert_eq!(linked(&fixture, "current").as_deref(), Some("v1.1"));
    assert_eq!(fixture.systemd.unit("proj1.service"), running("v1.1"));
    assert_eq!(fixture.compose.brought_up("proj1").as_deref(), Some("v1.1"));
}

/// A version that changes the unit, like a new secret, restarts it: the unit's process starts
/// with what the unit says.
#[test]
#[traced_test]
async fn enable_service_returns_200_restarts_a_docker_projects_unit_when_it_changed() {
    let fixture = TestFixture::new(function_name!()).await;
    install_docker(&fixture, "v1").await;
    install_archive(&fixture, "deployment.proj1.v1.docker.secret", "v2").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    assert_eq!(enable(&fixture, "v2").await, StatusCode::OK);

    assert_eq!(fixture.systemd.unit("proj1.service"), running("v2.1"));
}

/// Like ant-lumberjack's 718 deploy: the new version crashed on start, which stopped the old one
/// too. The version before runs again, and `current` says so, or a restart or a reboot would pick
/// up the one that never ran.
#[test]
#[traced_test]
async fn enable_service_returns_422_runs_the_version_before_when_the_version_crashes() {
    let fixture = TestFixture::new(function_name!()).await;
    install(&fixture, "v1").await;
    install(&fixture, "v2").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);
    fixture.systemd.crash_on_start("v2.1");

    assert_eq!(
        enable(&fixture, "v2").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    assert_eq!(linked(&fixture, "current").as_deref(), Some("v1.1"));
    assert_eq!(linked(&fixture, "previous"), None);
    assert_eq!(fixture.systemd.unit("proj1.service"), running("v1.1"));
}

/// A first version has none before it: nothing runs, and nothing is current to start on a reboot.
#[test]
#[traced_test]
async fn enable_service_returns_422_leaves_nothing_current_when_a_first_version_crashes() {
    let fixture = TestFixture::new(function_name!()).await;
    install(&fixture, "v1").await;
    fixture.systemd.crash_on_start("v1.1");

    assert_eq!(
        enable(&fixture, "v1").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    assert_eq!(linked(&fixture, "current"), None);
    assert_eq!(
        fixture.systemd.unit("proj1.service").map(|u| u.active),
        Some("failed".to_string())
    );
}

/// Like antworker007's deploy: systemd wouldn't start the unit at all, so the old version kept
/// running, and `current` must say so.
#[test]
#[traced_test]
async fn enable_service_returns_500_keeps_the_version_before_when_systemd_refuses_to_start_it() {
    let fixture = TestFixture::new(function_name!()).await;
    install(&fixture, "v1").await;
    install(&fixture, "v2").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);
    fixture.systemd.lose_unit_file(SLICE_NAME);
    fixture.systemd.reload().await.unwrap();

    assert_eq!(
        enable(&fixture, "v2").await,
        StatusCode::INTERNAL_SERVER_ERROR
    );

    assert_eq!(linked(&fixture, "current").as_deref(), Some("v1.1"));
    assert_eq!(linked(&fixture, "previous"), None);
    assert_eq!(fixture.systemd.unit("proj1.service"), running("v1.1"));
}

#[test]
#[traced_test]
async fn enable_service_returns_200_keeps_accepting_connections_through_the_restart() {
    let fixture = TestFixture::new(function_name!()).await;
    install_webservice(&fixture, "v1").await;
    install_webservice(&fixture, "v2").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    assert_eq!(enable(&fixture, "v2").await, StatusCode::OK);

    assert_eq!(fixture.systemd.unit("proj1.service"), running("v2.1"));
    assert!(fixture.systemd.listening(PORT));
    assert!(!fixture.systemd.dropped(PORT));
}

/// A service that bound its port itself moves onto the socket that outlives it.
#[test]
#[traced_test]
async fn enable_service_returns_200_moves_a_service_onto_its_socket() {
    let fixture = TestFixture::new(function_name!()).await;
    install(&fixture, "v1").await;
    install_webservice(&fixture, "v2").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    assert_eq!(enable(&fixture, "v2").await, StatusCode::OK);

    assert_eq!(fixture.systemd.unit("proj1.service"), running("v2.1"));
    assert_eq!(
        fixture.systemd.unit("proj1.socket").map(|u| u.active),
        Some("active".to_string())
    );
    assert!(fixture.systemd.listening(PORT));
}

/// systemd counts a version that never reports ready as failed to start, like one that crashed,
/// and the socket keeps the port while the version before starts again.
#[test]
#[traced_test]
async fn enable_service_returns_422_runs_the_version_before_when_the_version_never_reports_ready() {
    let fixture = TestFixture::new(function_name!()).await;
    install_webservice(&fixture, "v1").await;
    install_webservice(&fixture, "v2").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);
    fixture.systemd.never_ready("v2.1");

    assert_eq!(
        enable(&fixture, "v2").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    assert_eq!(linked(&fixture, "current").as_deref(), Some("v1.1"));
    assert_eq!(fixture.systemd.unit("proj1.service"), running("v1.1"));
    assert!(!fixture.systemd.dropped(PORT));
}

/// The version before binds its port itself and never reports ready: it runs again with its own
/// unit, not the one written for the version that crashed.
#[test]
#[traced_test]
async fn enable_service_returns_422_runs_the_version_before_on_its_own_unit() {
    let fixture = TestFixture::new(function_name!()).await;
    install(&fixture, "v1").await;
    install_webservice(&fixture, "v2").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);
    fixture.systemd.crash_on_start("v2.1");

    assert_eq!(
        enable(&fixture, "v2").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    assert_eq!(linked(&fixture, "current").as_deref(), Some("v1.1"));
    assert_eq!(fixture.systemd.unit("proj1.service"), running("v1.1"));
}

/// A stopped service's socket would start it again on the next connection.
#[test]
#[traced_test]
async fn disable_service_returns_200_stops_listening() {
    let fixture = TestFixture::new(function_name!()).await;
    install_webservice(&fixture, "v1").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    let response = fixture
        .client
        .delete("/service/service")
        .json(&json!({ "service_id": "proj1" }))
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(!fixture.systemd.listening(PORT));
    assert_eq!(fixture.systemd.unit("proj1.socket"), None);
    assert_eq!(fixture.systemd.unit("proj1.service"), None);
}

#[test]
#[traced_test]
async fn disable_service_returns_400_path_traversal_service_id() {
    let fixture = TestFixture::new(function_name!()).await;

    let response = fixture
        .client
        .delete("/service/service")
        .json(&json!({ "service_id": "../escaped" }))
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[test]
#[traced_test]
async fn service_bounce_returns_400_path_traversal_service_id() {
    let fixture = TestFixture::new(function_name!()).await;

    let response = fixture
        .client
        .post("/service/bounce")
        .json(&BounceServiceRequest {
            service_id: "../escaped".to_string(),
        })
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

/// Only an installed service can be restarted, nothing is asked of systemd otherwise.
#[test]
#[traced_test]
async fn service_bounce_returns_404_not_installed() {
    let fixture = TestFixture::new(function_name!()).await;

    let response = fixture
        .client
        .post("/service/bounce")
        .json(&BounceServiceRequest {
            service_id: "ant-on-the-web".to_string(),
        })
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// proj1 with an identity: anthill.json `tls`.
async fn install_with_identity(fixture: &TestFixture, version: &str) {
    install_archive(fixture, "deployment.proj1.v1.tls", version).await
}

/// proj1's `tls/` directory.
fn tls_dir(fixture: &TestFixture) -> std::path::PathBuf {
    fixture.credstore_dir.join("proj1").join("tls")
}

/// The three files written straight into `tls/`, as spiffe-helper wrote them before ant-identity.
fn write_in_place(fixture: &TestFixture) {
    let dir = tls_dir(fixture);
    std::fs::create_dir_all(&dir).unwrap();
    for file in ["cert.pem", "key.pem", "roots.pem"] {
        std::fs::write(dir.join(file), "PEM").unwrap();
    }
}

/// What ant-identity publishes once the agent issues the identity unit its certificate.
fn issue(fixture: &TestFixture) {
    let issued = tempfile::TempDir::new().unwrap();
    for file in ["cert.pem", "key.pem", "roots.pem"] {
        std::fs::write(issued.path().join(file), "PEM").unwrap();
    }
    ant_library::tls::publish(issued.path(), &tls_dir(fixture)).unwrap();
}

#[test]
#[traced_test]
async fn enable_service_returns_200_runs_a_tls_projects_identity_unit() {
    let fixture = TestFixture::new(function_name!()).await;
    install_with_identity(&fixture, "v1").await;
    issue(&fixture);

    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    assert_eq!(
        fixture
            .systemd
            .unit("proj1-identity.service")
            .map(|u| u.active),
        Some("active".to_string())
    );
    let unit = std::fs::read_to_string(fixture.unit_dir.join("proj1.service")).unwrap();
    assert_contains!(
        unit,
        &format!(
            "Environment=TYPESOFANTS_TLS_DIR={}\n",
            tls_dir(&fixture).display()
        )
    );
    let identity =
        std::fs::read_to_string(fixture.unit_dir.join("proj1-identity.service")).unwrap();
    assert_contains!(identity, "ant-notary-agent/current/spiffe-helper -config ");
    // spiffe-helper writes the files one at a time, so not where proj1 reads them: ant-identity
    // publishes them there together, run once they're written and signalled at each renewal.
    let config =
        std::fs::read_to_string(fixture.credstore_dir.join("proj1").join("identity.conf")).unwrap();
    let issued = fixture.credstore_dir.join("proj1").join("issued");
    assert_contains!(config, &format!("cert_dir = \"{}\"\n", issued.display()));
    assert_contains!(
        config,
        &format!(
            "cmd = \"{}\"\n",
            fixture
                .install_root_dir
                .join("ant-host-agent/current/ant-identity")
                .display()
        )
    );
    assert_contains!(
        config,
        &format!(
            "cmd_args = \"{} {}\"\n",
            issued.display(),
            tls_dir(&fixture).display()
        )
    );
    assert_contains!(config, "renew_signal = \"SIGUSR1\"\n");
    assert_eq!(fixture.systemd.unit("proj1.service"), running("v1.1"));
}

/// Its certificate never came, like with ant-notary-agent down: the version before keeps running
/// as it did, without an identity unit.
#[test]
#[traced_test]
async fn enable_service_returns_422_keeps_the_version_before_when_a_tls_project_gets_no_certificate(
) {
    let fixture = TestFixture::new(function_name!()).await;
    install_webservice(&fixture, "v1").await;
    install_with_identity(&fixture, "v2").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    assert_eq!(
        enable(&fixture, "v2").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    assert_eq!(linked(&fixture, "current").as_deref(), Some("v1.1"));
    assert_eq!(fixture.systemd.unit("proj1.service"), running("v1.1"));
    assert_eq!(fixture.systemd.unit("proj1-identity.service"), None);
    let unit = std::fs::read_to_string(fixture.unit_dir.join("proj1.service")).unwrap();
    assert!(!unit.contains("TYPESOFANTS_TLS_DIR"), "{unit}");
}

/// A host's first deploy of a service since ant-identity has its files from before, written in
/// place: the service starts once they're published, as a reader of `generation` like
/// ant-lumberjack's consul-template waits for them.
#[test]
#[traced_test]
async fn enable_service_returns_422_keeps_the_version_before_until_a_tls_projects_certificate_is_published(
) {
    let fixture = TestFixture::new(function_name!()).await;
    install_webservice(&fixture, "v1").await;
    install_with_identity(&fixture, "v2").await;
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);
    write_in_place(&fixture);

    assert_eq!(
        enable(&fixture, "v2").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    assert_eq!(fixture.systemd.unit("proj1.service"), running("v1.1"));
}

/// A service gone from the host takes its identity with it: its unit, and the files a copy of
/// would work until they expired.
#[test]
#[traced_test]
async fn disable_service_returns_200_removes_the_identity() {
    let fixture = TestFixture::new(function_name!()).await;
    install_with_identity(&fixture, "v1").await;
    issue(&fixture);
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    let response = fixture
        .client
        .delete("/service/service")
        .json(&json!({ "service_id": "proj1" }))
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(fixture.systemd.unit("proj1-identity.service"), None);
    assert!(!fixture.unit_dir.join("proj1-identity.service").exists());
    assert!(!tls_dir(&fixture).exists());
}

/// proj1 behind ant-bouncer: anthill.json `ports.bouncer`, in front of its metrics port.
async fn install_with_bouncer(fixture: &TestFixture, version: &str) {
    install_archive(fixture, "deployment.proj1.v1.bouncer", version).await
}

/// ant-bouncer runs beside the program, in its installation, as its identity, and stops and
/// starts with it.
#[test]
#[traced_test]
async fn enable_service_returns_200_runs_a_bouncer_in_front_of_the_program() {
    let fixture = TestFixture::new(function_name!()).await;
    install_with_bouncer(&fixture, "v1").await;
    issue(&fixture);

    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    assert_eq!(
        fixture
            .systemd
            .unit("proj1-bouncer.service")
            .map(|u| (u.enabled, u.active)),
        Some((true, "active".to_string()))
    );
    let bouncer = std::fs::read_to_string(fixture.unit_dir.join("proj1-bouncer.service")).unwrap();
    let root = fixture.install_root_dir.display();
    assert_contains!(bouncer, "PartOf=proj1.service\n");
    assert_contains!(
        bouncer,
        &format!("ExecStart={root}/ant-host-agent/current/ant-bouncer\n")
    );
    assert_contains!(bouncer, &format!("WorkingDirectory={root}/proj1/current\n"));
    assert_contains!(
        bouncer,
        &format!(
            "Environment=TYPESOFANTS_TLS_DIR={}\n",
            tls_dir(&fixture).display()
        )
    );
    assert_eq!(fixture.systemd.unit("proj1.service"), running("v1.1"));
}

#[test]
#[traced_test]
async fn enable_service_returns_200_removes_the_bouncer_its_manifest_dropped() {
    let fixture = TestFixture::new(function_name!()).await;
    install_with_bouncer(&fixture, "v1").await;
    install_with_identity(&fixture, "v2").await;
    issue(&fixture);
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    assert_eq!(enable(&fixture, "v2").await, StatusCode::OK);

    assert_eq!(fixture.systemd.unit("proj1-bouncer.service"), None);
    assert!(!fixture.unit_dir.join("proj1-bouncer.service").exists());
}

#[test]
#[traced_test]
async fn disable_service_returns_200_removes_the_bouncer() {
    let fixture = TestFixture::new(function_name!()).await;
    install_with_bouncer(&fixture, "v1").await;
    issue(&fixture);
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    let response = fixture
        .client
        .delete("/service/service")
        .json(&json!({ "service_id": "proj1" }))
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(fixture.systemd.unit("proj1-bouncer.service"), None);
    assert!(!fixture.unit_dir.join("proj1-bouncer.service").exists());
}

/// A service gone from the host takes its secrets with it: nothing of it is left in the
/// credstore.
#[test]
#[traced_test]
async fn disable_service_returns_200_removes_its_secrets() {
    let fixture = TestFixture::new(function_name!()).await;
    install_with_identity(&fixture, "v1").await;
    issue(&fixture);
    let response = fixture
        .client
        .post("/secret/secret?service_id=proj1&name=jwt")
        .body("hunter2".as_bytes().to_vec())
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    let response = fixture
        .client
        .delete("/service/service")
        .json(&json!({ "service_id": "proj1" }))
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(!fixture.credstore_dir.join("proj1").exists());
}

/// proj1 serving mutual TLS from a program that reads its certificate again only when told to,
/// anthill.json `tls.reload`, and that lists each caller it admits, like Prometheus.
async fn install_with_reload(fixture: &TestFixture, version: &str) {
    install_archive(fixture, "deployment.proj1.v1.reload", version).await
}

/// A new certificate or root reaches the program through its reload script, once all of it is
/// published.
#[test]
#[traced_test]
async fn enable_service_returns_200_reloads_a_tls_project_when_its_certificate_changes() {
    let fixture = TestFixture::new(function_name!()).await;
    install_with_reload(&fixture, "v1").await;
    issue(&fixture);

    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    let unit = std::fs::read_to_string(fixture.unit_dir.join("proj1.service")).unwrap();
    assert_contains!(
        unit,
        "ExecReload=/home/ant/service/proj1/current/reload.sh\n"
    );
    // ant-identity names a new generation there once all three files are in place.
    let path = std::fs::read_to_string(fixture.unit_dir.join("proj1-reload.path")).unwrap();
    assert_contains!(
        path,
        &format!(
            "PathChanged={}\n",
            tls_dir(&fixture).join("generation").display()
        )
    );
    assert!(!path.contains("cert.pem"), "{path}");
    assert_contains!(path, "Unit=proj1-reload.service\n");
    let reload = std::fs::read_to_string(fixture.unit_dir.join("proj1-reload.service")).unwrap();
    assert_contains!(
        reload,
        "ExecStart=systemctl try-reload-or-restart proj1.service\n"
    );
    assert_eq!(
        fixture.systemd.unit("proj1-reload.path").map(|u| u.active),
        Some("active".to_string())
    );
}

/// A program that must list each caller, like Prometheus, finds their names in its environment.
/// `user.*` names no one it could list.
#[test]
#[traced_test]
async fn enable_service_returns_200_names_a_tls_projects_callers() {
    let fixture = TestFixture::new(function_name!()).await;
    install_with_reload(&fixture, "v1").await;
    issue(&fixture);

    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    let unit = std::fs::read_to_string(fixture.unit_dir.join("proj1.service")).unwrap();
    assert_contains!(
        unit,
        "Environment=TYPESOFANTS_TLS_CALLERS=service.ant-monitor.beta,service.ant-monitor.infra,user.kasparpoland\n"
    );
}

/// The host's agent reads what each service serves, as its own identity, so a program listing its
/// callers by name admits it too.
#[test]
#[traced_test]
async fn enable_service_returns_200_admits_the_hosts_agent_to_a_tls_project() {
    let fixture = TestFixture::new(function_name!()).await;
    let agent_tls = fixture
        .credstore_dir
        .join(ant_library::identity::MACHINE_SERVICE_ID)
        .join("tls");
    std::fs::create_dir_all(&agent_tls).unwrap();
    ant_library_test::tls_fixture::Ca::new("test root")
        .issue_into("machine.antworker004", &agent_tls);
    install_with_reload(&fixture, "v1").await;
    issue(&fixture);

    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    let unit = std::fs::read_to_string(fixture.unit_dir.join("proj1.service")).unwrap();
    assert_contains!(
        unit,
        "Environment=TYPESOFANTS_TLS_CALLERS=service.ant-monitor.beta,service.ant-monitor.infra,user.kasparpoland,machine.antworker004\n"
    );
}

/// A version whose program reads its certificate by itself leaves no reload behind.
#[test]
#[traced_test]
async fn enable_service_returns_200_removes_the_reload_of_a_version_without_one() {
    let fixture = TestFixture::new(function_name!()).await;
    install_with_reload(&fixture, "v1").await;
    install_with_identity(&fixture, "v2").await;
    issue(&fixture);
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    assert_eq!(enable(&fixture, "v2").await, StatusCode::OK);

    assert_eq!(fixture.systemd.unit("proj1-reload.path"), None);
    assert!(!fixture.unit_dir.join("proj1-reload.path").exists());
    assert!(!fixture.unit_dir.join("proj1-reload.service").exists());
    let unit = std::fs::read_to_string(fixture.unit_dir.join("proj1.service")).unwrap();
    assert!(!unit.contains("ExecReload"), "{unit}");
}

/// A service gone from the host takes its reload with it.
#[test]
#[traced_test]
async fn disable_service_returns_200_removes_the_reload() {
    let fixture = TestFixture::new(function_name!()).await;
    install_with_reload(&fixture, "v1").await;
    issue(&fixture);
    assert_eq!(enable(&fixture, "v1").await, StatusCode::OK);

    let response = fixture
        .client
        .delete("/service/service")
        .json(&json!({ "service_id": "proj1" }))
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(fixture.systemd.unit("proj1-reload.path"), None);
    assert!(!fixture.unit_dir.join("proj1-reload.path").exists());
    assert!(!fixture.unit_dir.join("proj1-reload.service").exists());
}
