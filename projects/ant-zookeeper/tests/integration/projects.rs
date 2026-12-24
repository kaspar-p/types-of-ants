use std::fs;

use crate::fixture::Fixture;
use ant_zookeeper::routes::deployment::{
    GetDeploymentResponse, ListDeploymentsResponse, ServiceDeployments,
};
use ant_zookeeper::routes::projects::ProjectDeploymentView;
use ant_zookeeper::routes::service::{UpsertRevisionRequest, UpsertRevisionResponse};
use http::StatusCode;
use stdext::function_name;
use tracing_test::traced_test;

fn setup_gateway_secrets(fixture: &Fixture) {
    for env in ["beta", "prod"] {
        fixture.secret(env, "tls_cert", b"secret");
        fixture.secret(env, "tls_key", b"secret");
    }
}

async fn upload_artifact(fixture: &Fixture, rev_id: &str, arch: &str, version: &str) {
    let tarfile = fixture.make_tarfile_fixture("ant-gateway-v1", version);
    let file_bytes = fs::read(tarfile.path()).unwrap();

    let form = reqwest::multipart::Form::new().part(
        "file",
        reqwest::multipart::Part::bytes(file_bytes).file_name("artifact.tar.gz"),
    );

    let res = fixture
        .client
        .post("/service/artifact")
        .header("X-Ant-Revision", rev_id)
        .header("X-Ant-Project", "ant-gateway")
        .header("X-Ant-Architecture", arch)
        .header("X-Ant-Version", version)
        .multipart(form)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
}

async fn get_view(fixture: &Fixture) -> ProjectDeploymentView {
    let res = fixture.client.get("/projects/ant-gateway").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    res.json().await
}

#[tokio::test]
#[traced_test]
async fn projects_returns_200_no_activity() {
    let fixture = Fixture::new(function_name!()).await;

    let body = get_view(&fixture).await;
    assert!(body.build.is_none());
    assert!(body.active_pipelines.is_empty());
    assert!(body.latest_finished_pipeline.is_none());
}

#[tokio::test]
#[traced_test]
async fn projects_returns_200_build_in_progress() {
    let fixture = Fixture::new(function_name!()).await;
    setup_gateway_secrets(&fixture);

    let res = fixture
        .client
        .post("/service/revision")
        .json(&UpsertRevisionRequest {
            project: "ant-gateway".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let revision_resp: UpsertRevisionResponse = res.json().await;
    let rev_id = revision_resp.revision;

    upload_artifact(&fixture, &rev_id, "x86_64", "build-789").await;

    let body = get_view(&fixture).await;

    let build = body.build.unwrap();
    assert_eq!(build.revision_id, rev_id);
    assert_eq!(build.artifacts.len(), 1);
    assert_eq!(build.artifacts[0].architecture, "x86_64");
    assert_eq!(build.artifacts[0].build_version, "build-789");
    assert!(build.artifacts[0].size_bytes > 0);
    assert!(!build.artifacts[0].fingerprint.is_empty());
    assert_eq!(build.missing_architectures.len(), 2);

    assert!(body.active_pipelines.is_empty());
    assert!(body.latest_finished_pipeline.is_none());
}

#[tokio::test]
#[traced_test]
async fn projects_returns_200_build_activates_into_pipeline() {
    let fixture = Fixture::new(function_name!()).await;
    setup_gateway_secrets(&fixture);

    let res = fixture
        .client
        .post("/service/revision")
        .json(&UpsertRevisionRequest {
            project: "ant-gateway".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let revision_resp: UpsertRevisionResponse = res.json().await;
    let rev_id = revision_resp.revision;

    upload_artifact(&fixture, &rev_id, "x86_64", "build-100").await;
    upload_artifact(&fixture, &rev_id, "armv7", "build-100").await;
    upload_artifact(&fixture, &rev_id, "aarch64", "build-100").await;

    let body = get_view(&fixture).await;

    assert!(body.build.is_none());
    assert_eq!(body.active_pipelines.len(), 1);
    assert_eq!(body.active_pipelines[0].revision_id, rev_id);
    assert!(!body.active_pipelines[0].layers.is_empty());
    assert!(body.latest_finished_pipeline.is_none());
}

#[tokio::test]
#[traced_test]
async fn projects_returns_200_pipeline_finishes() {
    let fixture = Fixture::new(function_name!()).await;
    setup_gateway_secrets(&fixture);

    let res = fixture
        .client
        .post("/service/revision")
        .json(&UpsertRevisionRequest {
            project: "ant-gateway".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let revision_resp: UpsertRevisionResponse = res.json().await;
    let rev_id = revision_resp.revision;

    upload_artifact(&fixture, &rev_id, "x86_64", "build-200").await;
    upload_artifact(&fixture, &rev_id, "armv7", "build-200").await;
    upload_artifact(&fixture, &rev_id, "aarch64", "build-200").await;

    for _ in 0..20 {
        let res = fixture.client.post("/deployment/iteration").send().await;
        assert_eq!(res.status(), StatusCode::OK);

        let body = get_view(&fixture).await;
        if body.latest_finished_pipeline.is_some() {
            assert!(body.active_pipelines.is_empty());
            assert_eq!(body.latest_finished_pipeline.unwrap().revision_id, rev_id);
            return;
        }
    }

    panic!("Pipeline did not finish within 20 ticks");
}

#[tokio::test]
#[traced_test]
async fn projects_returns_200_new_build_after_finished() {
    let fixture = Fixture::new(function_name!()).await;
    setup_gateway_secrets(&fixture);

    // First revision: build + activate + run to completion
    let res = fixture
        .client
        .post("/service/revision")
        .json(&UpsertRevisionRequest {
            project: "ant-gateway".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let rev1: UpsertRevisionResponse = res.json().await;

    upload_artifact(&fixture, &rev1.revision, "x86_64", "build-300").await;
    upload_artifact(&fixture, &rev1.revision, "armv7", "build-300").await;
    upload_artifact(&fixture, &rev1.revision, "aarch64", "build-300").await;

    for _ in 0..20 {
        let res = fixture.client.post("/deployment/iteration").send().await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    // Second revision: start building
    let res = fixture
        .client
        .post("/service/revision")
        .json(&UpsertRevisionRequest {
            project: "ant-gateway".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let rev2: UpsertRevisionResponse = res.json().await;

    upload_artifact(&fixture, &rev2.revision, "x86_64", "build-400").await;

    let body = get_view(&fixture).await;

    let build = body.build.unwrap();
    assert_eq!(build.revision_id, rev2.revision);
    assert_eq!(build.artifacts.len(), 1);
    assert_eq!(build.missing_architectures.len(), 2);

    assert!(body.active_pipelines.is_empty());

    let finished = body.latest_finished_pipeline.unwrap();
    assert_eq!(finished.revision_id, rev1.revision);
}

/// Upload every architecture for a new ant-gateway revision so it activates into a deployment.
async fn activate_revision(fixture: &Fixture, version: &str) -> String {
    let res = fixture
        .client
        .post("/service/revision")
        .json(&UpsertRevisionRequest {
            project: "ant-gateway".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let rev_id = res.json::<UpsertRevisionResponse>().await.revision;

    upload_artifact(fixture, &rev_id, "x86_64", version).await;
    upload_artifact(fixture, &rev_id, "armv7", version).await;
    upload_artifact(fixture, &rev_id, "aarch64", version).await;

    rev_id
}

async fn list_deployments(fixture: &Fixture) -> ListDeploymentsResponse {
    let res = fixture.client.get("/deployment/deployments").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    res.json().await
}

fn gateway(body: &ListDeploymentsResponse) -> &ServiceDeployments {
    body.services
        .iter()
        .find(|s| s.service_id == "ant-gateway")
        .expect("ant-gateway listed")
}

#[tokio::test(flavor = "multi_thread")]
#[traced_test]
async fn service_artifact_returns_200_architectures_uploaded_at_once() {
    let fixture = Fixture::new(function_name!()).await;
    setup_gateway_secrets(&fixture);

    // anthill uploads every architecture's build at once, so the last ones can each see the
    // revision complete. Racing is luck, so race several revisions.
    for build in 0..8 {
        let version = format!("build-{build}");
        let res = fixture
            .client
            .post("/service/revision")
            .json(&UpsertRevisionRequest {
                project: "ant-gateway".to_string(),
            })
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        let rev_id = res.json::<UpsertRevisionResponse>().await.revision;

        tokio::join!(
            upload_artifact(&fixture, &rev_id, "x86_64", &version),
            upload_artifact(&fixture, &rev_id, "armv7", &version),
            upload_artifact(&fixture, &rev_id, "aarch64", &version),
        );

        let body = list_deployments(&fixture).await;
        let deployments = gateway(&body)
            .active
            .iter()
            .filter(|d| d.revision_id == rev_id)
            .count();
        assert_eq!(deployments, 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[traced_test]
async fn revision_activates_once() {
    let fixture = Fixture::new(function_name!()).await;

    let res = fixture
        .client
        .post("/service/revision")
        .json(&UpsertRevisionRequest {
            project: "ant-gateway".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let rev_id = res.json::<UpsertRevisionResponse>().await.revision;

    let activations =
        futures::future::join_all((0..8).map(|_| fixture.state.db.activate_revision(&rev_id)))
            .await;

    let activated = activations
        .into_iter()
        .map(|a| a.unwrap())
        .filter(|activated| *activated)
        .count();
    assert_eq!(activated, 1);
}

#[tokio::test]
#[traced_test]
async fn deployment_deployments_returns_200_no_deployments() {
    let fixture = Fixture::new(function_name!()).await;

    let body = list_deployments(&fixture).await;

    let service_ids: Vec<&str> = body
        .services
        .iter()
        .map(|s| s.service_id.as_str())
        .collect();
    assert_eq!(
        service_ids,
        vec!["ant-gateway", "ant-gateway-config", "ant-host-agent"]
    );
    for service in &body.services {
        assert!(service.latest_finished.is_none());
        assert!(service.active.is_empty());
    }
}

#[tokio::test]
#[traced_test]
async fn deployment_deployments_returns_200_services_json_edited_while_running() {
    let fixture = Fixture::new(function_name!()).await;
    let mut services: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&fixture.services_path).unwrap()).unwrap();
    services["hosts"]["antworker001"]["services"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({ "env": "prod", "project": "ant-worker-ebpf-exporter" }));
    fs::write(&fixture.services_path, services.to_string()).unwrap();

    let body = list_deployments(&fixture).await;

    let service_ids: Vec<&str> = body
        .services
        .iter()
        .map(|s| s.service_id.as_str())
        .collect();
    assert_eq!(
        service_ids,
        vec![
            "ant-gateway",
            "ant-gateway-config",
            "ant-host-agent",
            "ant-worker-ebpf-exporter"
        ]
    );
}

#[tokio::test]
#[traced_test]
async fn deployment_deployments_returns_200_active_deployment() {
    let fixture = Fixture::new(function_name!()).await;
    setup_gateway_secrets(&fixture);

    let rev_id = activate_revision(&fixture, "build-100").await;

    let body = list_deployments(&fixture).await;
    let gateway = gateway(&body);
    assert!(gateway.latest_finished.is_none());
    assert_eq!(gateway.active.len(), 1);
    assert_eq!(gateway.active[0].revision_id, rev_id);
    assert_eq!(gateway.active[0].version.as_deref(), Some("build-100"));
    assert_eq!(gateway.active[0].state, "active");
    assert!(gateway.active[0].finished_at.is_none());
}

#[tokio::test]
#[traced_test]
async fn deployment_deployments_returns_200_latest_finished_deployment() {
    let fixture = Fixture::new(function_name!()).await;
    setup_gateway_secrets(&fixture);

    let rev_id = activate_revision(&fixture, "build-200").await;

    for _ in 0..20 {
        let res = fixture.client.post("/deployment/iteration").send().await;
        assert_eq!(res.status(), StatusCode::OK);

        let body = list_deployments(&fixture).await;
        let gateway = gateway(&body);
        if let Some(latest) = &gateway.latest_finished {
            assert_eq!(latest.revision_id, rev_id);
            assert_eq!(latest.version.as_deref(), Some("build-200"));
            assert_eq!(latest.state, "finished");
            let finished_at = latest
                .finished_at
                .expect("finished deployment has finished_at");
            assert!(finished_at >= latest.started_at);
            assert!(gateway.active.is_empty());
            return;
        }
    }

    panic!("Deployment did not finish within 20 ticks");
}

#[tokio::test]
#[traced_test]
async fn deployment_deployment_returns_200_nodes() {
    let fixture = Fixture::new(function_name!()).await;
    setup_gateway_secrets(&fixture);

    let rev_id = activate_revision(&fixture, "build-300").await;
    let deployment_id = gateway(&list_deployments(&fixture).await).active[0]
        .deployment_id
        .clone();

    let res = fixture
        .client
        .get(&format!("/deployment/deployment/{deployment_id}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let body: GetDeploymentResponse = res.json().await;

    assert_eq!(body.service_id, "ant-gateway");
    assert_eq!(body.version.as_deref(), Some("build-300"));
    assert_eq!(body.artifacts.len(), 3);
    assert_eq!(body.pipeline.pipeline_id, deployment_id);
    assert_eq!(body.pipeline.revision_id, rev_id);
    assert!(!body.pipeline.layers.is_empty());
}

#[tokio::test]
#[traced_test]
async fn deployment_deployment_returns_404_unknown_deployment() {
    let fixture = Fixture::new(function_name!()).await;

    let res = fixture
        .client
        .get("/deployment/deployment/pipe-doesnotexist")
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

async fn cancel(fixture: &Fixture, deployment_id: &str) -> StatusCode {
    fixture
        .client
        .post(&format!("/deployment/deployment/{deployment_id}/cancel"))
        .send()
        .await
        .status()
}

async fn deployment_state(fixture: &Fixture, deployment_id: &str) -> String {
    let res = fixture
        .client
        .get(&format!("/deployment/deployment/{deployment_id}"))
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    res.json::<GetDeploymentResponse>().await.pipeline.state
}

#[tokio::test]
#[traced_test]
async fn deployment_deployment_cancel_returns_200_active_deployment() {
    let fixture = Fixture::new(function_name!()).await;
    setup_gateway_secrets(&fixture);
    activate_revision(&fixture, "build-500").await;
    let deployment_id = gateway(&list_deployments(&fixture).await).active[0]
        .deployment_id
        .clone();

    assert_eq!(cancel(&fixture, &deployment_id).await, StatusCode::OK);

    assert_eq!(
        deployment_state(&fixture, &deployment_id).await,
        "cancelled"
    );
    assert!(gateway(&list_deployments(&fixture).await).active.is_empty());
}

/// A deployment of a project no host ran had nothing in it and never finished, cancelling it is
/// the way out.
#[tokio::test]
#[traced_test]
async fn deployment_deployment_cancel_returns_200_deployment_with_nothing_to_do() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = fixture
        .state
        .db
        .create_revision("ant-gateway")
        .await
        .unwrap();
    let deployment_id = fixture
        .state
        .engine
        .create_pipeline("ant-gateway", &revision_id)
        .await
        .unwrap();
    fixture.state.engine.seal(&deployment_id).await.unwrap();

    assert_eq!(cancel(&fixture, &deployment_id).await, StatusCode::OK);

    assert_eq!(
        deployment_state(&fixture, &deployment_id).await,
        "cancelled"
    );
}

/// What already ended stays what it was.
#[tokio::test]
#[traced_test]
async fn deployment_deployment_cancel_returns_409_finished_deployment() {
    let fixture = Fixture::new(function_name!()).await;
    setup_gateway_secrets(&fixture);
    activate_revision(&fixture, "build-600").await;
    let deployment_id = gateway(&list_deployments(&fixture).await).active[0]
        .deployment_id
        .clone();
    for _ in 0..20 {
        let res = fixture.client.post("/deployment/iteration").send().await;
        assert_eq!(res.status(), StatusCode::OK);
        if deployment_state(&fixture, &deployment_id).await == "finished" {
            break;
        }
    }
    assert_eq!(deployment_state(&fixture, &deployment_id).await, "finished");

    assert_eq!(cancel(&fixture, &deployment_id).await, StatusCode::CONFLICT);

    assert_eq!(deployment_state(&fixture, &deployment_id).await, "finished");
}

#[tokio::test]
#[traced_test]
async fn deployment_deployment_cancel_returns_404_unknown_deployment() {
    let fixture = Fixture::new(function_name!()).await;

    assert_eq!(
        cancel(&fixture, "pipe-does-not-exist").await,
        StatusCode::NOT_FOUND
    );
}
