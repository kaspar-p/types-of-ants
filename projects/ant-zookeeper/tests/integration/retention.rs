use std::fs;

use ant_zookeeper::routes::service::{UpsertRevisionRequest, UpsertRevisionResponse};
use http::StatusCode;
use stdext::function_name;
use tokio::test;
use tracing_test::traced_test;

use crate::fixture::Fixture;

const PROJECT: &str = "ant-gateway";

/// Uploads ant-gateway `version`. It builds for one architecture, so the upload activates its
/// revision and makes its pipeline. The revision's id.
async fn deploy(fixture: &Fixture, version: &str) -> String {
    for env in ["beta", "prod"] {
        fixture.secret(env, "tls_cert", b"secret value");
        fixture.secret(env, "tls_key", b"secret value");
    }

    let res = fixture
        .client
        .post("/service/revision")
        .json(&UpsertRevisionRequest {
            project: PROJECT.to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let revision = res.json::<UpsertRevisionResponse>().await.revision;

    let archive = fixture.make_tarfile_fixture("ant-gateway-v1", version);
    let res = fixture
        .client
        .post("/service/artifact")
        .header("X-Ant-Revision", &revision)
        .header("X-Ant-Project", PROJECT)
        .header("X-Ant-Version", version)
        .header("X-Ant-Architecture", "aarch64")
        .multipart(
            reqwest::multipart::Form::new()
                .file("file", archive.path())
                .await
                .unwrap(),
        )
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    revision
}

/// `revision`'s pipeline, which an activation made.
async fn pipeline_of(fixture: &Fixture, revision: &str) -> String {
    let con = fixture.state.db.pool().get_owned().await.unwrap();
    con.query_one(
        "select pipeline_id from pipeline_engine_pipeline where revision_id = $1",
        &[&revision],
    )
    .await
    .unwrap()
    .get("pipeline_id")
}

/// Abandons `revision`'s deployment, as `ah tool deployments cancel` does.
async fn cancel(fixture: &Fixture, revision: &str) {
    let pipeline = pipeline_of(fixture, revision).await;
    fixture.state.engine.cancel(&pipeline).await.unwrap();
}

/// Uploads ant-gateway `version` and abandons its deployment, so nothing still needs it.
async fn deploy_and_cancel(fixture: &Fixture, version: &str) -> String {
    let revision = deploy(fixture, version).await;
    cancel(fixture, &revision).await;
    revision
}

/// Every step of `revision`'s deployment finished, as the engine leaves one that went through: the
/// hosts run it.
async fn finish(fixture: &Fixture, revision: &str) {
    let pipeline = pipeline_of(fixture, revision).await;
    let con = fixture.state.db.pool().get_owned().await.unwrap();
    con.execute(
        "
        update pipeline_engine_node
        set state = 'finished', started_at = now(), finished_at = now(), updated_at = now()
        where pipeline_id = $1
        ",
        &[&pipeline],
    )
    .await
    .unwrap();
    con.execute(
        "
        update pipeline_engine_pipeline
        set state = 'finished', finished_at = now(), updated_at = now()
        where pipeline_id = $1
        ",
        &[&pipeline],
    )
    .await
    .unwrap();
}

/// The versions whose artifact ant-zookeeper still has, which its rows and its files agree on.
async fn kept(fixture: &Fixture) -> Vec<String> {
    let suffix = ".bld";
    let prefix = format!("{PROJECT}.aarch64.");
    let mut files: Vec<String> = fs::read_dir(fixture.state.root_dir.join("artifacts-db"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .map(|name| {
            name.strip_prefix(&prefix)
                .and_then(|name| name.strip_suffix(suffix))
                .unwrap_or_else(|| panic!("an artifact named {name}"))
                .to_string()
        })
        .collect();
    files.sort();

    let con = fixture.state.db.pool().get_owned().await.unwrap();
    let mut rows: Vec<String> = con
        .query(
            "select build_version from artifact where project_id = $1",
            &[&PROJECT],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get("build_version"))
        .collect();
    rows.sort();

    assert_eq!(files, rows, "the artifact files and rows disagree");
    files
}

fn versions(versions: &[&str]) -> Vec<String> {
    versions.iter().map(|v| v.to_string()).collect()
}

#[test]
#[traced_test]
async fn service_artifact_returns_200_activation_keeps_the_four_newest_revisions() {
    let fixture = Fixture::new(function_name!()).await;

    for version in ["v1", "v2", "v3", "v4", "v5", "v6"] {
        deploy_and_cancel(&fixture, version).await;
    }

    assert_eq!(kept(&fixture).await, versions(&["v3", "v4", "v5", "v6"]));
}

/// The hosts run v1 still: v2 to v6 never got there.
#[test]
#[traced_test]
async fn service_artifact_returns_200_activation_keeps_what_the_hosts_run() {
    let fixture = Fixture::new(function_name!()).await;

    let v1 = deploy(&fixture, "v1").await;
    finish(&fixture, &v1).await;
    for version in ["v2", "v3", "v4", "v5", "v6"] {
        deploy_and_cancel(&fixture, version).await;
    }

    assert_eq!(
        kept(&fixture).await,
        versions(&["v1", "v3", "v4", "v5", "v6"])
    );
}

/// v1's deployment is still to run: newer revisions don't replace a pipeline that hasn't failed.
#[test]
#[traced_test]
async fn service_artifact_returns_200_activation_keeps_a_deployment_still_to_run() {
    let fixture = Fixture::new(function_name!()).await;

    deploy(&fixture, "v1").await;
    for version in ["v2", "v3", "v4", "v5", "v6"] {
        deploy_and_cancel(&fixture, version).await;
    }

    assert_eq!(
        kept(&fixture).await,
        versions(&["v1", "v3", "v4", "v5", "v6"])
    );
}

/// v2's deployment can still unwind, and an unwind puts back the newest revision older than it
/// that finished on each host, v1, which the hosts no longer run: they run v3.
#[test]
#[traced_test]
async fn service_artifact_returns_200_activation_keeps_what_an_unwind_restores() {
    let fixture = Fixture::new(function_name!()).await;

    let v1 = deploy(&fixture, "v1").await;
    finish(&fixture, &v1).await;
    deploy(&fixture, "v2").await;
    let v3 = deploy(&fixture, "v3").await;
    finish(&fixture, &v3).await;
    for version in ["v4", "v5", "v6", "v7", "v8"] {
        deploy_and_cancel(&fixture, version).await;
    }

    assert_eq!(
        kept(&fixture).await,
        versions(&["v1", "v2", "v3", "v5", "v6", "v7", "v8"])
    );
}

/// An upload writes its file before its row, so only a start, with no upload running, removes
/// files no row names: from before retention, or a run killed between the two.
#[test]
#[traced_test]
async fn prune_artifacts_at_startup_removes_files_no_artifact_names() {
    let fixture = Fixture::new(function_name!()).await;
    deploy(&fixture, "v1").await;
    fs::write(
        fixture
            .state
            .root_dir
            .join("artifacts-db")
            .join(format!("{PROJECT}.aarch64.v0.bld")),
        "an artifact from before retention",
    )
    .unwrap();

    ant_zookeeper::artifacts::prune_at_startup(&fixture.state)
        .await
        .unwrap();

    assert_eq!(kept(&fixture).await, versions(&["v1"]));
}

/// A version built again names the same file as its first build, like `ah deploy` from changes not
/// yet committed, whose version is HEAD's: the first build's revision goes, the file stays.
#[test]
#[traced_test]
async fn service_artifact_returns_200_activation_keeps_a_file_a_newer_revision_names() {
    let fixture = Fixture::new(function_name!()).await;

    for version in ["v1", "v2", "v3", "v4", "v1"] {
        deploy_and_cancel(&fixture, version).await;
    }

    assert_eq!(kept(&fixture).await, versions(&["v1", "v2", "v3", "v4"]));
}
