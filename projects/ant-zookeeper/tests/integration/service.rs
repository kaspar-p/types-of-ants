use std::{
    fs::{create_dir_all, exists, File},
    io::Write,
    path::Path,
};

use ant_zookeeper::{
    event_loop::transition::Event as E,
    routes::{
        pipeline::{
            AddHostToHostGroupRequest, CreateHostGroupRequest, CreateHostGroupResponse,
            PutPipelineRequest, PutPipelineStage,
        },
        service::{UpsertRevisionRequest, UpsertRevisionResponse},
    },
};
use assertables::assert_contains;
use http::StatusCode;
use stdext::function_name;
use tokio::test;
use tracing_test::traced_test;

use crate::fixture::{self, Fixture};

fn digest(path: &Path) -> String {
    sha256::try_digest(path).unwrap()
}

#[test]
#[traced_test]
async fn service_artifact_returns_400_if_bad_revision_header() {
    let fixture = fixture::Fixture::new(function_name!()).await;

    {
        let req = reqwest::multipart::Form::new();
        let res = fixture
            .client
            .post("/service/artifact")
            .header("X-Ant-Revision", "not-a-real-rev")
            .header("X-Ant-Project", "ant-gateway")
            .header("X-Ant-Version", "v1")
            .header("X-Ant-Architecture", "aarch64")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
}

#[test]
#[traced_test]
async fn service_artifact_returns_400_if_no_headers() {
    let fixture = fixture::Fixture::new(function_name!()).await;

    // Create revision
    let revision = {
        let req = UpsertRevisionRequest {
            project: "ant-gateway".to_string(),
        };
        let res = fixture
            .client
            .post("/service/revision")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: UpsertRevisionResponse = res.json().await;

        body.revision
    };

    {
        let req = reqwest::multipart::Form::new();
        let res = fixture
            .client
            .post("/service/artifact")
            // .header("X-Ant-Revision", &revision)
            .header("X-Ant-Project", "ant-gateway")
            .header("X-Ant-Version", "v1")
            .header("X-Ant-Architecture", "aarch64")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    {
        let req = reqwest::multipart::Form::new();
        let res = fixture
            .client
            .post("/service/artifact")
            .header("X-Ant-Revision", &revision)
            .header("X-Ant-Project", "ant-gateway")
            // .header("X-Ant-Version", "v1")
            .header("X-Ant-Architecture", "aarch64")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    {
        let req = reqwest::multipart::Form::new();
        let res = fixture
            .client
            .post("/service/artifact")
            .header("X-Ant-Revision", &revision)
            .header("X-Ant-Project", "ant-gateway")
            .header("X-Ant-Version", "v1")
            // .header("X-Ant-Architecture", "aarch64")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    // bad arch header
    {
        let req = reqwest::multipart::Form::new();
        let res = fixture
            .client
            .post("/service/artifact")
            .header("X-Ant-Revision", &revision)
            .header("X-Ant-Project", "ant-gateway")
            .header("X-Ant-Version", "v1")
            .header("X-Ant-Architecture", "something-else")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
}

#[test]
#[traced_test]
async fn service_artifact_returns_400_if_asking_for_unknown_secrets() {
    let fixture = fixture::Fixture::new(function_name!()).await;

    let archive = fixture.make_tarfile_fixture("ant-gateway-v1");

    let req = reqwest::multipart::Form::new()
        .file("file", archive.path())
        .await
        .unwrap();

    let res = fixture
        .client
        .post("/service/artifact")
        .header("X-Ant-Project", "ant-gateway")
        .header("X-Ant-Version", "v1")
        .header("X-Ant-Architecture", "aarch64")
        .multipart(req)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[test]
#[traced_test]
async fn service_artifact_returns_200_happy_path() {
    let fixture = fixture::Fixture::new(function_name!()).await;

    // register secrets
    {
        let secret_root = fixture.state.root_dir.join("secrets-db");
        let paths = vec![
            secret_root.join("beta").join("tls_cert.secret"),
            secret_root.join("prod").join("tls_cert.secret"),
            secret_root.join("beta").join("tls_key.secret"),
            secret_root.join("prod").join("tls_key.secret"),
        ];
        for p in paths {
            create_dir_all(p.parent().unwrap()).unwrap();
            let mut file = File::create(p).unwrap();
            file.write_all("secret value".as_bytes()).unwrap();
        }
    }

    // Create revision
    let revision = {
        let req = UpsertRevisionRequest {
            project: "ant-gateway".to_string(),
        };
        let res = fixture
            .client
            .post("/service/revision")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: UpsertRevisionResponse = res.json().await;

        body.revision
    };

    let archive = fixture.make_tarfile_fixture("ant-gateway-v1");
    let input_digest = digest(&archive.path());

    let req = reqwest::multipart::Form::new()
        .file("file", archive.path())
        .await
        .unwrap();

    let res = fixture
        .client
        .post("/service/artifact")
        .header("X-Ant-Revision", &revision)
        .header("X-Ant-Project", "ant-gateway")
        .header("X-Ant-Version", "v1")
        .header("X-Ant-Architecture", "aarch64")
        .multipart(req)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);

    let output_path = fixture
        .state
        .root_dir
        .join("artifacts-db")
        .join("ant-gateway.aarch64.v1.bld");

    assert_eq!(
        (output_path.clone(), exists(output_path.clone()).unwrap()),
        (output_path.clone(), true)
    );

    let output_digest = digest(&output_path);

    assert_eq!(input_digest, output_digest);
}

#[test]
#[traced_test]
async fn service_artifact_includes_env_file() {
    let fixture = fixture::Fixture::new(function_name!()).await;

    // register secrets
    {
        let secret_root = fixture.state.root_dir.join("secrets-db");
        let paths = vec![
            secret_root.join("beta").join("jwt.secret"),
            secret_root.join("prod").join("jwt.secret"),
        ];
        for p in paths {
            create_dir_all(p.parent().unwrap()).unwrap();
            let mut file = File::create(p).unwrap();
            file.write_all("secret value".as_bytes()).unwrap();
        }
    }

    // REPLICATE
    {
        // Create host group
        let host_group_id = {
            let req = CreateHostGroupRequest {
                name: "hg".to_string(),
                project: "ant-host-agent".to_string(),
                environment: "beta".to_string(),
            };

            let res = fixture
                .client
                .post("/pipeline/host-group/host-group")
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);

            let body: CreateHostGroupResponse = res.json().await;

            body.id
        };

        // Add 001 (aarch64) to hg
        {
            let req = AddHostToHostGroupRequest {
                host_group_id: host_group_id.clone(),
                host_id: "antworker001".to_string(),
            };
            let res = fixture
                .client
                .post("/pipeline/host-group/host")
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
        }

        // Create beta stage
        {
            let req = PutPipelineRequest {
                name: "agents".to_string(),
                stages: vec![vec![PutPipelineStage {
                    name: "beta-deployment".to_string(),
                    host_group_ids: vec![host_group_id.clone()],
                }]],
            };

            let res = fixture
                .client
                .post("/pipeline/pipeline")
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
        }

        // REGISTER
        let (archive, revision) = {
            // Create revision
            let revision = {
                let req = UpsertRevisionRequest {
                    project: "ant-host-agent".to_string(),
                };
                let res = fixture
                    .client
                    .post("/service/revision")
                    .json(&req)
                    .send()
                    .await;

                assert_eq!(res.status(), StatusCode::OK);
                let body: UpsertRevisionResponse = res.json().await;

                body.revision
            };

            let archive = fixture.make_tarfile_fixture("ant-host-agent-and-proj1-v1");
            let input_digest = digest(&archive.path());

            let req = reqwest::multipart::Form::new()
                .file("file", &archive.path())
                .await
                .unwrap();

            let res = fixture
                .client
                .post("/service/artifact")
                .header("X-Ant-Revision", &revision)
                .header("X-Ant-Project", "ant-host-agent")
                .header("X-Ant-Version", "v1")
                .header("X-Ant-Architecture", "x86")
                .multipart(req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);

            let output_path = fixture
                .state
                .root_dir
                .join("artifacts-db")
                .join("ant-host-agent.x86_64.v1.bld");

            assert_eq!(
                (output_path.clone(), exists(output_path.clone()).unwrap()),
                (output_path.clone(), true)
            );

            let output_digest = digest(&output_path);

            assert_eq!(input_digest, output_digest);

            // Iterate pipeline once
            {
                let res = fixture.client.post("/deployment/iteration").send().await;
                assert_eq!(res.status(), StatusCode::OK);
            }

            (archive, revision)
        };

        // register other arches
        {
            let res = fixture
                .client
                .post("/service/artifact")
                .header("X-Ant-Revision", &revision)
                .header("X-Ant-Project", "ant-host-agent")
                .header("X-Ant-Version", "v1")
                .header("X-Ant-Architecture", "raspbian")
                .multipart(
                    reqwest::multipart::Form::new()
                        .file("file", &archive.path())
                        .await
                        .unwrap(),
                )
                .send()
                .await;
            assert_eq!(res.status(), StatusCode::OK);

            // Iterate pipeline once
            {
                let res = fixture.client.post("/deployment/iteration").send().await;
                assert_eq!(res.status(), StatusCode::OK);
            }
        }

        {
            let res = fixture
                .client
                .post("/service/artifact")
                .header("X-Ant-Revision", &revision)
                .header("X-Ant-Project", "ant-host-agent")
                .header("X-Ant-Version", "v1")
                .header("X-Ant-Architecture", "aarch64")
                .multipart(
                    reqwest::multipart::Form::new()
                        .file("file", &archive.path())
                        .await
                        .unwrap(),
                )
                .send()
                .await;
            assert_eq!(res.status(), StatusCode::OK);

            // Iterate pipeline once
            {
                let res = fixture.client.post("/deployment/iteration").send().await;
                assert_eq!(res.status(), StatusCode::OK);
            }
        }

        // Iterate pipeline once
        {
            let res = fixture.client.post("/deployment/iteration").send().await;
            assert_eq!(res.status(), StatusCode::OK);
        }

        let revisions = fixture.state.db.list_revisions().await.unwrap();
        let rev = &revisions[0];
        assert_eq!(revisions.len(), 1);
        let revision_id = rev.id.clone();

        let get_events = || async { crate::deployment::get_events(&fixture, &revision_id).await };

        for _ in 0..4 {
            let res = fixture.client.post("/deployment/iteration").send().await;
            assert_eq!(res.status(), StatusCode::OK);
        }

        let e = get_events().await;
        assert!(matches!(e[0].1, E::PipelineStarted { .. }));
        assert!(matches!(e[1].1, E::StageStarted { .. }));
        assert!(matches!(e[2].1, E::ArtifactRegistered { .. }));
        assert!(matches!(e[3].1, E::ArtifactRegistered { .. }));
        assert!(matches!(e[4].1, E::ArtifactRegistered { .. }));
        assert!(matches!(e[5].1, E::StageFinished { .. }));
        assert!(matches!(e[6].1, E::StageStarted { .. }));
        assert!(matches!(e[7].1, E::HostGroupStarted { .. }));
        assert!(matches!(e[8].1, E::HostStarted { .. }));
        assert!(matches!(e[9].1, E::HostArtifactReplicated { .. }));
        assert_eq!(e.len(), 10);

        // FINALLY, assert that the replication of the artifact on the host contains a .env file containing the "beta" fields
        let dir = beta_installation(&fixture, "ant-host-agent");

        assert!(std::fs::exists(dir.join("ant-host-agent")).unwrap());
        assert!(std::fs::exists(dir.join("ant-host-agent.service")).unwrap());
        assert!(std::fs::exists(dir.join(".env")).unwrap());
        let env_file_content = std::fs::read_to_string(dir.join(".env")).unwrap();
        assert!(env_file_content.contains("TYPESOFANTS_ENV=\"beta\""));
        assert!(env_file_content.contains("PERSIST_DIR=\"/home/ant/persist/ant-host-agent\""));
        assert!(env_file_content.contains("ANT_HOST_AGENT_PORT=\"3232\""));
        assert!(env_file_content.contains(
            "ANT_FS_HOST_PORTS=\"[{\\\"tls\\\":false,\\\"url\\\":\\\"antworker002.hosts.\
             typesofants.org:3237\\\"}]\""
        ));
    }
}

#[test]
#[traced_test]
async fn service_artifact_docker_compose_includes_variables() {
    let fixture = Fixture::new(function_name!()).await;

    // register secrets
    {
        let secret_root = fixture.state.root_dir.join("secrets-db");
        let paths = vec![
            secret_root.join("beta").join("tls_cert.secret"),
            secret_root.join("prod").join("tls_cert.secret"),
            secret_root.join("beta").join("tls_key.secret"),
            secret_root.join("prod").join("tls_key.secret"),
        ];
        for p in paths {
            create_dir_all(p.parent().unwrap()).unwrap();
            let mut file = File::create(p).unwrap();
            file.write_all("secret value".as_bytes()).unwrap();
        }
    }

    // REPLICATE
    {
        // Create host group
        let host_group_id = {
            let req = CreateHostGroupRequest {
                name: "hg".to_string(),
                project: "ant-gateway".to_string(),
                environment: "beta".to_string(),
            };

            let res = fixture
                .client
                .post("/pipeline/host-group/host-group")
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);

            let body: CreateHostGroupResponse = res.json().await;
            body.id
        };

        // Add 001 (aarch64) to hg
        {
            let req = AddHostToHostGroupRequest {
                host_group_id: host_group_id.clone(),
                host_id: "antworker002".to_string(),
            };
            let res = fixture
                .client
                .post("/pipeline/host-group/host")
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
        }

        // Create beta stage
        {
            let req = PutPipelineRequest {
                name: "proxy".to_string(),
                stages: vec![vec![PutPipelineStage {
                    name: "beta-deployment".to_string(),
                    host_group_ids: vec![host_group_id.clone()],
                }]],
            };

            let res = fixture
                .client
                .post("/pipeline/pipeline")
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
        }

        // REGISTER
        let (archive, revision) = {
            // create revision
            let revision = {
                let req = UpsertRevisionRequest {
                    project: "ant-gateway".to_string(),
                };
                let res = fixture
                    .client
                    .post("/service/revision")
                    .json(&req)
                    .send()
                    .await;

                assert_eq!(res.status(), StatusCode::OK);
                let body: UpsertRevisionResponse = res.json().await;

                body.revision
            };

            let archive = fixture.make_tarfile_fixture("ant-gateway-v1");
            let input_digest = digest(archive.path());

            // register artifact
            {
                let req = reqwest::multipart::Form::new()
                    .file("file", archive.path())
                    .await
                    .unwrap();

                let res = fixture
                    .client
                    .post("/service/artifact")
                    .header("X-Ant-Revision", &revision)
                    .header("X-Ant-Project", "ant-gateway")
                    .header("X-Ant-Architecture", "x86")
                    .header("X-Ant-Version", "v1")
                    .multipart(req)
                    .send()
                    .await;

                assert_eq!(res.status(), StatusCode::OK);
            }

            let output_path = fixture
                .state
                .root_dir
                .join("artifacts-db")
                .join("ant-gateway.x86_64.v1.bld");

            assert_eq!(
                (output_path.clone(), exists(output_path.clone()).unwrap()),
                (output_path.clone(), true)
            );

            let output_digest = digest(&output_path);

            assert_eq!(input_digest, output_digest);

            // Iterate pipeline once
            {
                let res = fixture.client.post("/deployment/iteration").send().await;
                assert_eq!(res.status(), StatusCode::OK);
            }

            (archive, revision)
        };

        // register other arches
        {
            let res = fixture
                .client
                .post("/service/artifact")
                .header("X-Ant-Revision", &revision)
                .header("X-Ant-Project", "ant-gateway")
                .header("X-Ant-Version", "v1")
                .header("X-Ant-Architecture", "raspbian")
                .multipart(
                    reqwest::multipart::Form::new()
                        .file("file", archive.path())
                        .await
                        .unwrap(),
                )
                .send()
                .await;
            assert_eq!(res.status(), StatusCode::OK);

            // Iterate pipeline once
            {
                let res = fixture.client.post("/deployment/iteration").send().await;
                assert_eq!(res.status(), StatusCode::OK);
            }
        }

        {
            let res = fixture
                .client
                .post("/service/artifact")
                .header("X-Ant-Revision", &revision)
                .header("X-Ant-Project", "ant-gateway")
                .header("X-Ant-Version", "v1")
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

            // Iterate pipeline once
            {
                let res = fixture.client.post("/deployment/iteration").send().await;
                assert_eq!(res.status(), StatusCode::OK);
            }
        }

        // Iterate pipeline once
        {
            let res = fixture.client.post("/deployment/iteration").send().await;
            assert_eq!(res.status(), StatusCode::OK);
        }

        let revisions = fixture.state.db.list_revisions().await.unwrap();
        let rev = &revisions[0];
        assert_eq!(revisions.len(), 1);
        let revision_id = rev.id.clone();

        let get_events = || async { crate::deployment::get_events(&fixture, &revision_id).await };

        for _ in 0..4 {
            let res = fixture.client.post("/deployment/iteration").send().await;
            assert_eq!(res.status(), StatusCode::OK);
        }

        let e = get_events().await;
        assert!(matches!(e[0].1, E::PipelineStarted { .. }));
        assert!(matches!(e[1].1, E::StageStarted { .. }));
        assert!(matches!(e[2].1, E::ArtifactRegistered { .. }));
        assert!(matches!(e[3].1, E::ArtifactRegistered { .. }));
        assert!(matches!(e[4].1, E::ArtifactRegistered { .. }));
        assert!(matches!(e[5].1, E::StageFinished { .. }));
        assert!(matches!(e[6].1, E::StageStarted { .. }));
        assert!(matches!(e[7].1, E::HostGroupStarted { .. }));
        assert!(matches!(e[8].1, E::HostStarted { .. }));
        assert!(matches!(e[9].1, E::HostArtifactReplicated { .. }));
        assert_eq!(e.len(), 10);

        // FINALLY, assert that the replication of the artifact on the host contains a .env file containing the "beta" fields
        let dir = beta_installation(&fixture, "ant-gateway");

        assert!(std::fs::exists(dir.join("ant-gateway.service")).unwrap());
        // Secrets are pushed to the host separately, never inside the artifact.
        assert!(!std::fs::exists(dir.join("secrets")).unwrap());
        assert!(std::fs::exists(dir.join("docker-compose.yml")).unwrap());
        let compose_yml_content = std::fs::read_to_string(dir.join("docker-compose.yml")).unwrap();
        assert_contains!(compose_yml_content, "- ant-gateway:latest"); // tags
        assert_contains!(compose_yml_content, "- ant-gateway:v1"); // tags
        assert_contains!(compose_yml_content, "VERSION: \"v1\""); // environment
        assert_contains!(
            compose_yml_content,
            "ANT_GATEWAY_FQDN: \"test.typesofants.org\""
        ); // environment

        let systemd_content = std::fs::read_to_string(dir.join("ant-gateway.service")).unwrap();
        assert_contains!(
            systemd_content,
            r#"--listen-at-fake-port=":test.typesofants.org""#
        );
        assert_contains!(systemd_content, r#"--flag=val1"#);
        assert_contains!(systemd_content, r#"--some_flag=val1 --other_flag=val2"#);

        assert!(std::fs::exists(dir.join(".env")).unwrap());
        let env_file_content = std::fs::read_to_string(dir.join(".env")).unwrap();
        assert_contains!(
            env_file_content,
            r#"ANT_GATEWAY_JSON_DATA="{\"some\":\"data\"}""#
        );
        assert_contains!(env_file_content, r#"TYPESOFANTS_ENV="beta""#);
        assert_contains!(
            env_file_content,
            r#"PERSIST_DIR="/home/ant/persist/ant-gateway""#
        );
        assert_contains!(
            env_file_content,
            r#"ANT_GATEWAY_FQDN="test.typesofants.org""#
        );
        assert_contains!(env_file_content, r#"VERSION="v1""#);
        assert_contains!(
            env_file_content,
            r#"ANT_GATEWAY_FLAGS_FROM_ENV="--flag=val1 --flag2=\"val2\"""#
        );

        // And additional variables from the services.json file.
        assert_contains!(env_file_content, r#"ADDITIONAL_KEY_2="ADDITIONAL_VALUE_2""#);
        assert_contains!(env_file_content, r#"ADDITIONAL_KEY_3="a b=c""#);
        assert_contains!(
            env_file_content,
            r#"ANT_GATEWAY_FLAGS_FROM_ADDITIONAL="--some_flag=val1 --other_flag=val2""#
        );
    }
}

#[test]
#[traced_test]
async fn service_revision_returns_200_with_same_if_architectures_unfinished() {
    let fixture = Fixture::new(function_name!()).await;

    // register secrets
    {
        let secret_root = fixture.state.root_dir.join("secrets-db");
        let paths = vec![
            secret_root.join("beta").join("jwt.secret"),
            secret_root.join("prod").join("jwt.secret"),
        ];
        for p in paths {
            create_dir_all(p.parent().unwrap()).unwrap();
            let mut file = File::create(p).unwrap();
            file.write_all("secret value".as_bytes()).unwrap();
        }
    }

    // Create revision
    let revision1 = {
        let req = UpsertRevisionRequest {
            project: "ant-host-agent".to_string(),
        };
        let res = fixture
            .client
            .post("/service/revision")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: UpsertRevisionResponse = res.json().await;

        body.revision
    };

    let archive = fixture.make_tarfile_fixture("ant-host-agent-and-proj1-v1");

    // register artifact (x86)
    {
        let req = reqwest::multipart::Form::new()
            .file("file", archive.path())
            .await
            .unwrap();

        let res = fixture
            .client
            .post("/service/artifact")
            .header("X-Ant-Revision", &revision1)
            .header("X-Ant-Project", "ant-host-agent")
            .header("X-Ant-Architecture", "x86")
            .header("X-Ant-Version", "v1")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    // ask for new revision for same project
    let revision2 = {
        let req = UpsertRevisionRequest {
            project: "ant-host-agent".to_string(),
        };
        let res = fixture
            .client
            .post("/service/revision")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: UpsertRevisionResponse = res.json().await;

        body.revision
    };

    assert_eq!(revision1, revision2);

    // register artifact (armv7)
    {
        let req = reqwest::multipart::Form::new()
            .file("file", archive.path())
            .await
            .unwrap();

        let res = fixture
            .client
            .post("/service/artifact")
            .header("X-Ant-Revision", &revision1)
            .header("X-Ant-Project", "ant-host-agent")
            .header("X-Ant-Architecture", "armv7")
            .header("X-Ant-Version", "v1")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    let revision3 = {
        let req = UpsertRevisionRequest {
            project: "ant-host-agent".to_string(),
        };
        let res = fixture
            .client
            .post("/service/revision")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: UpsertRevisionResponse = res.json().await;

        body.revision
    };

    assert_eq!(revision1, revision3);

    // register artifact (aarch64)
    {
        let req = reqwest::multipart::Form::new()
            .file("file", archive.path())
            .await
            .unwrap();

        let res = fixture
            .client
            .post("/service/artifact")
            .header("X-Ant-Revision", &revision1)
            .header("X-Ant-Project", "ant-host-agent")
            .header("X-Ant-Architecture", "aarch64")
            .header("X-Ant-Version", "v1")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    // but now, all architectures are satisfied and same version, and we move on to next revision
    let revision4 = {
        let req = UpsertRevisionRequest {
            project: "ant-host-agent".to_string(),
        };
        let res = fixture
            .client
            .post("/service/revision")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: UpsertRevisionResponse = res.json().await;

        body.revision
    };

    assert_ne!(revision4, revision1);
}

#[test]
#[traced_test]
async fn service_revision_returns_200_with_same_if_version_differs() {
    let fixture = Fixture::new(function_name!()).await;

    // register secrets
    {
        let secret_root = fixture.state.root_dir.join("secrets-db");
        let paths = vec![
            secret_root.join("beta").join("jwt.secret"),
            secret_root.join("prod").join("jwt.secret"),
        ];
        for p in paths {
            create_dir_all(p.parent().unwrap()).unwrap();
            let mut file = File::create(p).unwrap();
            file.write_all("secret value".as_bytes()).unwrap();
        }
    }

    // Create revision
    let revision1 = {
        let req = UpsertRevisionRequest {
            project: "ant-host-agent".to_string(),
        };
        let res = fixture
            .client
            .post("/service/revision")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: UpsertRevisionResponse = res.json().await;

        body.revision
    };

    let archive = fixture.make_tarfile_fixture("ant-host-agent-and-proj1-v1");

    // register artifact (x86 v1)
    {
        let req = reqwest::multipart::Form::new()
            .file("file", archive.path())
            .await
            .unwrap();

        let res = fixture
            .client
            .post("/service/artifact")
            .header("X-Ant-Revision", &revision1)
            .header("X-Ant-Project", "ant-host-agent")
            .header("X-Ant-Architecture", "x86")
            .header("X-Ant-Version", "v1")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    // register artifact (x86 v2)
    {
        let req = reqwest::multipart::Form::new()
            .file("file", archive.path())
            .await
            .unwrap();

        let res = fixture
            .client
            .post("/service/artifact")
            .header("X-Ant-Revision", &revision1)
            .header("X-Ant-Project", "ant-host-agent")
            .header("X-Ant-Architecture", "x86")
            .header("X-Ant-Version", "v2")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    // register artifact (armv7 v1)
    {
        let req = reqwest::multipart::Form::new()
            .file("file", archive.path())
            .await
            .unwrap();

        let res = fixture
            .client
            .post("/service/artifact")
            .header("X-Ant-Revision", &revision1)
            .header("X-Ant-Project", "ant-host-agent")
            .header("X-Ant-Architecture", "armv7")
            .header("X-Ant-Version", "v1")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    // register artifact (aarch64 v2, armv7 is still on v1)
    {
        let req = reqwest::multipart::Form::new()
            .file("file", archive.path())
            .await
            .unwrap();

        let res = fixture
            .client
            .post("/service/artifact")
            .header("X-Ant-Revision", &revision1)
            .header("X-Ant-Project", "ant-host-agent")
            .header("X-Ant-Architecture", "aarch64")
            .header("X-Ant-Version", "v2")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    let revision2 = {
        let req = UpsertRevisionRequest {
            project: "ant-host-agent".to_string(),
        };
        let res = fixture
            .client
            .post("/service/revision")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: UpsertRevisionResponse = res.json().await;

        body.revision
    };

    assert_eq!(revision2, revision1);

    // register new artifact (armv7 v2), now every architecture is on v2
    {
        let req = reqwest::multipart::Form::new()
            .file("file", archive.path())
            .await
            .unwrap();

        let res = fixture
            .client
            .post("/service/artifact")
            .header("X-Ant-Revision", &revision1)
            .header("X-Ant-Project", "ant-host-agent")
            .header("X-Ant-Architecture", "armv7")
            .header("X-Ant-Version", "v2")
            .multipart(req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    let revision3 = {
        let req = UpsertRevisionRequest {
            project: "ant-host-agent".to_string(),
        };
        let res = fixture
            .client
            .post("/service/revision")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: UpsertRevisionResponse = res.json().await;

        body.revision
    };

    assert_ne!(revision3, revision2);
    assert_ne!(revision3, revision1);
}

/// The installation of `service`'s version "v1" that was replicated for beta. A run replicates
/// once per environment onto the one test host, as v1.1 and v1.2 in either order.
fn beta_installation(fixture: &Fixture, service: &str) -> std::path::PathBuf {
    let service_dir = fixture.ant_host_agent_state.install_root_dir.join(service);
    std::fs::read_dir(&service_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("v1."))
        .find(|p| {
            std::fs::read_to_string(p.join(".env"))
                .map(|env| env.contains("TYPESOFANTS_ENV=\"beta\""))
                .unwrap_or(false)
        })
        .unwrap_or_else(|| {
            panic!(
                "no beta installation of {service} in {}",
                service_dir.display()
            )
        })
}

#[test]
#[traced_test]
async fn cert_cert_returns_400_no_environments() {
    let fixture = Fixture::new(function_name!()).await;

    let res = fixture
        .client
        .post("/cert/cert")
        .json(&serde_json::json!({ "domains": ["typesofants.org"], "environments": [] }))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

/// Let's Encrypt allows few certificates a week: within a day of the last attempt, nothing is asked.
#[test]
#[traced_test]
async fn cert_cert_returns_429_attempted_within_a_day() {
    let fixture = Fixture::new(function_name!()).await;
    let certs = fixture.state.root_dir.join("certs-db");
    std::fs::create_dir_all(&certs).unwrap();
    std::fs::write(certs.join("last-attempt"), chrono::Utc::now().to_rfc3339()).unwrap();

    let res = fixture
        .client
        .post("/cert/cert")
        .json(&serde_json::json!({ "domains": ["typesofants.org"], "environments": ["prod"] }))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
}
