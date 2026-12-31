use std::fs;

use ant_library::sd::{writer::Registration, Role};
use ant_library_test::db::TestDatabase;
use ant_zookeeper::{
    dns::RecordContent,
    pipeline::dispatch::dispatch,
    pipeline_engine::engine::{Dispatch, DispatchDirection, Node},
    routes::service::{UpsertRevisionRequest, UpsertRevisionResponse},
};
use assertables::assert_contains;
use http::StatusCode;
use stdext::function_name;
use tokio::test;
use tracing_test::traced_test;

use crate::fixture::Fixture;

async fn upload_artifact(fixture: &Fixture, rev_id: &str, arch: &str, version: &str) {
    upload_archive(
        fixture,
        "ant-host-agent-and-proj1-v1",
        rev_id,
        arch,
        version,
    )
    .await
}

async fn upload_archive(fixture: &Fixture, archive: &str, rev_id: &str, arch: &str, version: &str) {
    let archive = fixture.make_tarfile_fixture(archive, version);
    let req = reqwest::multipart::Form::new()
        .file("file", archive.path())
        .await
        .unwrap();
    let res = fixture
        .client
        .post("/service/artifact")
        .header("X-Ant-Revision", rev_id)
        .header("X-Ant-Project", "ant-host-agent")
        .header("X-Ant-Architecture", arch)
        .header("X-Ant-Version", version)
        .multipart(req)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
}

async fn upsert_revision(fixture: &Fixture) -> String {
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
    res.json::<UpsertRevisionResponse>().await.revision
}

fn artifact_replication_dispatch(revision_id: &str, host_id: &str, version: &str) -> Dispatch {
    let event = serde_json::json!({
        "type": "artifact_replication",
        "host_id": host_id,
        "service_id": "ant-host-agent",
        "environment": "beta",
    });
    let node = Node {
        node_id: format!("test-node-{version}"),
        revision_id: revision_id.to_string(),
        event: event.to_string(),
        state: "executable".to_string(),
        resource_key: None,
    };
    Dispatch {
        direction: DispatchDirection::Deploy,
        revision_id: revision_id.to_string(),
        node,
    }
}

#[test]
#[traced_test]
async fn dispatch_artifact_replication_registers_and_installs_service() {
    let fixture = Fixture::new(function_name!()).await;

    // replicate_artifact_step needs a tmp dir for tarball repacking
    tokio::fs::create_dir_all(fixture.state.root_dir.join("tmp"))
        .await
        .unwrap();

    // ant-host-agent-and-proj1-v1/anthill.json requires a "jwt" secret in all environments
    // (register_artifact validates secrets for both "beta" and "prod")
    for env in ["beta", "prod"] {
        fixture.secret(env, "jwt", b"secret");
    }

    let revision_id = upsert_revision(&fixture).await;
    // antworker001 has arch aarch64 in the seed data
    upload_artifact(&fixture, &revision_id, "aarch64", "v1").await;

    let d = artifact_replication_dispatch(&revision_id, "antworker001", "v1");

    dispatch(fixture.state.clone(), d).await.unwrap();

    assert!(
        fixture
            .ant_host_agent_state
            .archive_root_dir
            .join("deployment.ant-host-agent.v1.tar.gz")
            .exists(),
        "register_service should store the tarball"
    );
    assert!(
        fixture
            .ant_host_agent_state
            .install_root_dir
            .join("ant-host-agent")
            .join("v1.1")
            .exists(),
        "install_service should unpack to versioned dir"
    );
}

/// A project with an identity gets its entry on the host before the host gets the project, so
/// the identity unit finds it when the version starts. ant-host-agent's own is machine.<host>.
#[test]
#[traced_test]
async fn dispatch_artifact_replication_writes_the_identity_entry() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = revision_of_archive(&fixture, "ant-host-agent-tls-v1", b"secret").await;

    dispatch(
        fixture.state.clone(),
        artifact_replication_dispatch(&revision_id, "antworker001", "v1"),
    )
    .await
    .unwrap();

    assert_eq!(
        *fixture.registrar.entries.lock().unwrap(),
        vec![(
            "antworker001".to_string(),
            "machine.antworker001".to_string(),
            "ant-host-agent".to_string(),
        )]
    );
}

/// Certificates outlive a dead ant-notary, and so does deploying: a host that already has its
/// entry gets its certificate, one without fails at enable_service (ANT-ERR-217).
#[test]
#[traced_test]
async fn dispatch_artifact_replication_replicates_with_ant_notary_down() {
    let fixture = Fixture::new(function_name!()).await;
    fixture
        .registrar
        .down
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let revision_id = revision_of_archive(&fixture, "ant-host-agent-tls-v1", b"secret").await;

    dispatch(
        fixture.state.clone(),
        artifact_replication_dispatch(&revision_id, "antworker001", "v1"),
    )
    .await
    .unwrap();
}

#[test]
#[traced_test]
async fn dispatch_artifact_replication_writes_no_entry_without_tls() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = revision_with_secret(&fixture, b"secret").await;

    dispatch(
        fixture.state.clone(),
        artifact_replication_dispatch(&revision_id, "antworker001", "v1"),
    )
    .await
    .unwrap();

    assert!(fixture.registrar.entries.lock().unwrap().is_empty());
}

/// A compose file naming a variable no build.cfg defines would render it empty, like ports `":"`,
/// which docker-compose refuses: the host must never get it.
#[test]
#[traced_test]
async fn dispatch_artifact_replication_refuses_a_compose_file_with_an_undefined_variable() {
    let fixture = Fixture::new(function_name!()).await;
    tokio::fs::create_dir_all(fixture.state.root_dir.join("tmp"))
        .await
        .unwrap();
    for env in ["beta", "prod"] {
        fixture.secret(env, "jwt", b"secret");
    }
    let revision_id = upsert_revision(&fixture).await;
    upload_archive(
        &fixture,
        "ant-host-agent-undefined-variable-v1",
        &revision_id,
        "aarch64",
        "v1",
    )
    .await;

    let err = dispatch(
        fixture.state.clone(),
        artifact_replication_dispatch(&revision_id, "antworker001", "v1"),
    )
    .await
    .unwrap_err();

    assert_contains!(format!("{err:#}"), "ANT_NEVER_DEFINED_PORT");
    assert!(
        !fixture
            .ant_host_agent_state
            .install_root_dir
            .join("ant-host-agent")
            .exists(),
        "the host got the installation"
    );
}

/// What's left in ant-zookeeper's scratch directory, `tmp/`.
fn scratch(fixture: &Fixture) -> Vec<String> {
    fs::read_dir(fixture.state.root_dir.join("tmp"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

/// Replication unpacks the artifact once per host: a copy left behind each time filled the
/// laptop's disk, one artifact's size per host per deploy.
#[test]
#[traced_test]
async fn dispatch_artifact_replication_leaves_no_scratch_behind() {
    let fixture = Fixture::new(function_name!()).await;
    tokio::fs::create_dir_all(fixture.state.root_dir.join("tmp"))
        .await
        .unwrap();
    for env in ["beta", "prod"] {
        fixture.secret(env, "jwt", b"secret");
    }
    let revision_id = upsert_revision(&fixture).await;
    upload_artifact(&fixture, &revision_id, "aarch64", "v1").await;

    dispatch(
        fixture.state.clone(),
        artifact_replication_dispatch(&revision_id, "antworker001", "v1"),
    )
    .await
    .unwrap();

    assert_eq!(scratch(&fixture), Vec::<String>::new());
}

/// The tarball made for a host is sent to it and needed again by no one: a copy kept of each was
/// 23 GB, the oldest holding the secrets artifacts carried until 2026-11-26.
#[test]
#[traced_test]
async fn dispatch_artifact_replication_keeps_no_copy_of_what_it_sends() {
    let fixture = Fixture::new(function_name!()).await;
    for env in ["beta", "prod"] {
        fixture.secret(env, "jwt", b"secret");
    }
    let revision_id = upsert_revision(&fixture).await;
    upload_artifact(&fixture, &revision_id, "aarch64", "v1").await;

    dispatch(
        fixture.state.clone(),
        artifact_replication_dispatch(&revision_id, "antworker001", "v1"),
    )
    .await
    .unwrap();

    assert!(
        !fixture.state.root_dir.join("services-db").exists(),
        "ant-zookeeper kept the tarball it sent"
    );
}

#[test]
#[traced_test]
async fn dispatch_artifact_replication_leaves_no_scratch_behind_when_it_fails() {
    let fixture = Fixture::new(function_name!()).await;
    tokio::fs::create_dir_all(fixture.state.root_dir.join("tmp"))
        .await
        .unwrap();
    for env in ["beta", "prod"] {
        fixture.secret(env, "jwt", b"secret");
    }
    let revision_id = upsert_revision(&fixture).await;
    upload_archive(
        &fixture,
        "ant-host-agent-undefined-variable-v1",
        &revision_id,
        "aarch64",
        "v1",
    )
    .await;

    dispatch(
        fixture.state.clone(),
        artifact_replication_dispatch(&revision_id, "antworker001", "v1"),
    )
    .await
    .unwrap_err();

    assert_eq!(scratch(&fixture), Vec::<String>::new());
}

/// The host's ant-host-agent installation `current`, its VERSION `version`.
fn host_runs(fixture: &Fixture, version: &str) {
    let installation = fixture
        .ant_host_agent_state
        .install_root_dir
        .join("ant-host-agent")
        .join(format!("{version}.1"));
    fs::create_dir_all(&installation).unwrap();
    fs::write(installation.join("VERSION"), version).unwrap();
    std::os::unix::fs::symlink(
        &installation,
        installation.parent().unwrap().join("current"),
    )
    .unwrap();
}

fn deployment_verification_dispatch(revision_id: &str) -> Dispatch {
    let node = Node {
        node_id: "test-node-dv".to_string(),
        revision_id: revision_id.to_string(),
        event: serde_json::json!({
            "type": "deployment_verification",
            "host_id": "antworker001",
            "service_id": "ant-host-agent",
            "environment": "beta",
        })
        .to_string(),
        state: "executable".to_string(),
        resource_key: None,
    };
    Dispatch {
        direction: DispatchDirection::Deploy,
        revision_id: revision_id.to_string(),
        node,
    }
}

#[test]
#[traced_test]
async fn dispatch_deployment_verification_passes_when_the_host_runs_the_revision() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = revision_with_secret(&fixture, b"secret").await;
    host_runs(&fixture, "v1");

    dispatch(
        fixture.state.clone(),
        deployment_verification_dispatch(&revision_id),
    )
    .await
    .unwrap();
}

#[test]
#[traced_test]
async fn dispatch_deployment_verification_fails_when_the_host_runs_another_version() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = revision_with_secret(&fixture, b"secret").await;
    host_runs(&fixture, "v0");

    let err = dispatch(
        fixture.state.clone(),
        deployment_verification_dispatch(&revision_id),
    )
    .await
    .unwrap_err();

    assert_contains!(format!("{err:#}"), "v0");
}

/// Writes the "jwt" secret that ant-host-agent-and-proj1-v1/anthill.json requires, then uploads
/// that artifact. Returns the revision.
async fn revision_with_secret(fixture: &Fixture, value: &[u8]) -> String {
    revision_of_archive(fixture, "ant-host-agent-and-proj1-v1", value).await
}

/// Writes the "jwt" secret the test archives' anthill.json require, then uploads `archive` as the
/// revision's only artifact.
async fn revision_of_archive(fixture: &Fixture, archive: &str, value: &[u8]) -> String {
    tokio::fs::create_dir_all(fixture.state.root_dir.join("tmp"))
        .await
        .unwrap();
    for env in ["beta", "prod"] {
        fixture.secret(env, "jwt", value);
    }

    let revision_id = upsert_revision(fixture).await;
    upload_archive(fixture, archive, &revision_id, "aarch64", "v1").await;
    revision_id
}

fn secret_push_dispatch(revision_id: &str, host_id: &str) -> Dispatch {
    let event = serde_json::json!({
        "type": "secret_push",
        "host_id": host_id,
        "service_id": "ant-host-agent",
        "environment": "beta",
    });
    Dispatch {
        direction: DispatchDirection::Deploy,
        revision_id: revision_id.to_string(),
        node: Node {
            node_id: "test-node-secrets".to_string(),
            revision_id: revision_id.to_string(),
            event: event.to_string(),
            state: "executable".to_string(),
            resource_key: None,
        },
    }
}

#[test]
#[traced_test]
async fn dispatch_secret_push_writes_the_manifest_secrets_to_the_host() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = revision_with_secret(&fixture, b"hunter2").await;

    dispatch(
        fixture.state.clone(),
        secret_push_dispatch(&revision_id, "antworker001"),
    )
    .await
    .unwrap();

    let pushed = fixture
        .ant_host_agent_state
        .credstore_dir
        .join("ant-host-agent")
        .join("jwt.secret");
    assert_eq!(fs::read_to_string(pushed).unwrap(), "hunter2");
}

#[test]
#[traced_test]
async fn dispatch_artifact_replication_leaves_secrets_out_of_the_artifact() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = revision_with_secret(&fixture, b"hunter2").await;

    dispatch(
        fixture.state.clone(),
        artifact_replication_dispatch(&revision_id, "antworker001", "v1"),
    )
    .await
    .unwrap();

    let installed = fixture
        .ant_host_agent_state
        .install_root_dir
        .join("ant-host-agent")
        .join("v1.1");
    assert!(installed.exists());
    assert!(!installed.join("secrets").exists());
}

/// secrets-db holds the secret encrypted, the host gets it decrypted.
#[test]
#[traced_test]
async fn dispatch_secret_push_decrypts_the_secret() {
    let fixture = Fixture::new(function_name!()).await;
    for env in ["beta", "prod"] {
        fixture.secret(env, "jwt", b"hunter2");
    }
    tokio::fs::create_dir_all(fixture.state.root_dir.join("tmp"))
        .await
        .unwrap();
    let revision_id = upsert_revision(&fixture).await;
    upload_archive(
        &fixture,
        "ant-host-agent-and-proj1-v1",
        &revision_id,
        "aarch64",
        "v1",
    )
    .await;

    dispatch(
        fixture.state.clone(),
        secret_push_dispatch(&revision_id, "antworker001"),
    )
    .await
    .unwrap();

    let pushed = fixture
        .ant_host_agent_state
        .credstore_dir
        .join("ant-host-agent")
        .join("jwt.secret");
    assert_eq!(fs::read_to_string(pushed).unwrap(), "hunter2");
}

/// Key material isn't text: the exact bytes reach the host.
#[test]
#[traced_test]
async fn dispatch_secret_push_writes_binary_secrets() {
    let fixture = Fixture::new(function_name!()).await;
    let key: &[u8] = &[0xff, 0x00, 0xfe, 0x80, 0x0a];
    let revision_id = revision_with_secret(&fixture, key).await;

    dispatch(
        fixture.state.clone(),
        secret_push_dispatch(&revision_id, "antworker001"),
    )
    .await
    .unwrap();

    let pushed = fixture
        .ant_host_agent_state
        .credstore_dir
        .join("ant-host-agent")
        .join("jwt.secret");
    assert_eq!(fs::read(pushed).unwrap(), key);
}

fn route_dispatch(step: &str, revision_id: &str, direction: DispatchDirection) -> Dispatch {
    route_dispatch_in(step, revision_id, direction, "prod")
}

fn route_dispatch_in(
    step: &str,
    revision_id: &str,
    direction: DispatchDirection,
    environment: &str,
) -> Dispatch {
    Dispatch {
        direction,
        revision_id: revision_id.to_string(),
        node: Node {
            node_id: "test-node-routes".to_string(),
            revision_id: revision_id.to_string(),
            event: serde_json::json!({
                "type": step,
                "service_id": "ant-host-agent",
                "environment": environment,
            })
            .to_string(),
            state: "executable".to_string(),
            resource_key: None,
        },
    }
}

/// A revision whose anthill.json routes ant-host-agent.typesofants.org, internally.
async fn routed_revision(fixture: &Fixture) -> String {
    revision_of_archive(fixture, "ant-host-agent-routed-v1", b"hunter2").await
}

/// A revision whose anthill.json routes typesofants.org/api publicly, with DNS kept elsewhere like
/// the main site's.
async fn site_revision(fixture: &Fixture) -> String {
    revision_of_archive(fixture, "ant-host-agent-site-v1", b"hunter2").await
}

/// A revision whose anthill.json routes all of typesofants.org, its home page kept for visitors
/// without the auth cookie.
async fn cached_revision(fixture: &Fixture) -> String {
    revision_of_archive(fixture, "ant-host-agent-cached-v1", b"hunter2").await
}

fn gateway_route(project: &str, domain: &str) -> ant_gateway_config::route::Route {
    ant_gateway_config::route::Route {
        project: project.to_string(),
        env: "prod".to_string(),
        domain: domain.to_string(),
        paths: vec![],
        visibility: ant_gateway_config::route::Visibility::Public,
        upstreams: vec![ant_gateway_config::route::Upstream {
            host: "antworker001.hosts.typesofants.org".to_string(),
            port: 3232,
        }],
        cache: None,
        tls: false,
        role: None,
        callers: vec![],
    }
}

/// The manifest's route, with the hosts that run the project in that environment as upstreams.
#[test]
#[traced_test]
async fn dispatch_route_proxy_update_pushes_the_manifest_routes() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = routed_revision(&fixture).await;

    dispatch(
        fixture.state.clone(),
        route_dispatch(
            "route_proxy_update",
            &revision_id,
            DispatchDirection::Deploy,
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        fixture.ant_gateway_config_state.routes().await,
        vec![ant_gateway_config::route::Route {
            visibility: ant_gateway_config::route::Visibility::Internal,
            ..gateway_route("ant-host-agent", "ant-host-agent.typesofants.org")
        }]
    );
}

/// A project serving mutual TLS is reached over it, and its internal route lets only its callers
/// through, each by the name ant-gateway checks.
#[test]
#[traced_test]
async fn dispatch_route_proxy_update_pushes_an_internal_routes_callers() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id =
        revision_of_archive(&fixture, "ant-host-agent-internal-tls-v1", b"hunter2").await;

    dispatch(
        fixture.state.clone(),
        route_dispatch(
            "route_proxy_update",
            &revision_id,
            DispatchDirection::Deploy,
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        fixture.ant_gateway_config_state.routes().await,
        vec![ant_gateway_config::route::Route {
            visibility: ant_gateway_config::route::Visibility::Internal,
            tls: true,
            callers: vec![
                "service.ant-monitor-fe.prod".to_string(),
                "service.ant-monitor-fe.infra".to_string(),
                "user.kasparpoland".to_string(),
            ],
            ..gateway_route("ant-host-agent", "ant-host-agent.typesofants.org")
        }]
    );
}

/// A program behind ant-bouncer is reached through it, over mutual TLS, never on its own port.
#[test]
#[traced_test]
async fn dispatch_route_proxy_update_proxies_to_the_bouncer() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = revision_of_archive(&fixture, "ant-host-agent-bouncer-v1", b"hunter2").await;

    dispatch(
        fixture.state.clone(),
        route_dispatch(
            "route_proxy_update",
            &revision_id,
            DispatchDirection::Deploy,
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        fixture.ant_gateway_config_state.routes().await,
        vec![ant_gateway_config::route::Route {
            visibility: ant_gateway_config::route::Visibility::Internal,
            upstreams: vec![ant_gateway_config::route::Upstream {
                host: "antworker001.hosts.typesofants.org".to_string(),
                port: 3290,
            }],
            tls: true,
            callers: vec![
                "service.ant-gateway.prod".to_string(),
                "service.ant-gateway.infra".to_string(),
                "user.kasparpoland".to_string(),
            ],
            ..gateway_route("ant-host-agent", "ant-host-agent.typesofants.org")
        }]
    );
}

/// Global infrastructure's route is its environment's, with that environment's callers, but its
/// certificate names it as infra.
#[test]
#[traced_test]
async fn dispatch_route_proxy_update_requires_global_infrastructures_infra_name() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id =
        revision_of_archive(&fixture, "ant-host-agent-infra-tls-v1", b"hunter2").await;

    dispatch(
        fixture.state.clone(),
        route_dispatch(
            "route_proxy_update",
            &revision_id,
            DispatchDirection::Deploy,
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        fixture.ant_gateway_config_state.routes().await,
        vec![ant_gateway_config::route::Route {
            visibility: ant_gateway_config::route::Visibility::Internal,
            tls: true,
            role: Some("infra".to_string()),
            callers: vec![
                "service.ant-monitor-fe.prod".to_string(),
                "service.ant-monitor-fe.infra".to_string(),
                "user.kasparpoland".to_string(),
            ],
            ..gateway_route("ant-host-agent", "ant-host-agent.typesofants.org")
        }]
    );
}

/// A route whose DNS is kept elsewhere is still served by the gateway.
#[test]
#[traced_test]
async fn dispatch_route_proxy_update_pushes_routes_with_external_dns() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = site_revision(&fixture).await;

    dispatch(
        fixture.state.clone(),
        route_dispatch(
            "route_proxy_update",
            &revision_id,
            DispatchDirection::Deploy,
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        fixture.ant_gateway_config_state.routes().await,
        vec![ant_gateway_config::route::Route {
            paths: vec!["/api".to_string()],
            ..gateway_route("ant-host-agent", "typesofants.org")
        }]
    );
}

/// What the manifest keeps of a route's pages, the gateway keeps.
#[test]
#[traced_test]
async fn dispatch_route_proxy_update_pushes_the_routes_cache() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = cached_revision(&fixture).await;

    dispatch(
        fixture.state.clone(),
        route_dispatch(
            "route_proxy_update",
            &revision_id,
            DispatchDirection::Deploy,
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        fixture.ant_gateway_config_state.routes().await,
        vec![ant_gateway_config::route::Route {
            cache: Some(ant_gateway_config::route::RouteCache {
                paths: vec!["/".to_string()],
                cookie: "typesofants_auth".to_string(),
                seconds: 10,
            }),
            ..gateway_route("ant-host-agent", "typesofants.org")
        }]
    );
}

/// A route the manifest no longer has goes, other projects' routes stay.
#[test]
#[traced_test]
async fn dispatch_route_proxy_update_removes_routes_the_manifest_dropped() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = routed_revision(&fixture).await;
    let gateway = &fixture.ant_gateway_config_state;
    gateway
        .put(gateway_route(
            "ant-host-agent",
            "old-ant-host-agent.typesofants.org",
        ))
        .await
        .unwrap();
    gateway
        .put(gateway_route("ant-monitor", "ant-monitor.typesofants.org"))
        .await
        .unwrap();

    dispatch(
        fixture.state.clone(),
        route_dispatch(
            "route_proxy_update",
            &revision_id,
            DispatchDirection::Deploy,
        ),
    )
    .await
    .unwrap();

    let mut domains: Vec<String> = gateway
        .routes()
        .await
        .into_iter()
        .map(|r| r.domain)
        .collect();
    domains.sort();
    assert_eq!(
        domains,
        vec![
            "ant-host-agent.typesofants.org",
            "ant-monitor.typesofants.org"
        ]
    );
}

/// There's one gateway, prod's. Beta's routes reach it under beta's names, to beta's hosts, so
/// beta.typesofants.org needs no port of its own.
#[test]
#[traced_test]
async fn dispatch_route_proxy_update_pushes_beta_routes_to_the_one_gateway() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = site_revision(&fixture).await;

    dispatch(
        fixture.state.clone(),
        route_dispatch_in(
            "route_proxy_update",
            &revision_id,
            DispatchDirection::Deploy,
            "beta",
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        fixture.ant_gateway_config_state.routes().await,
        vec![ant_gateway_config::route::Route {
            env: "beta".to_string(),
            paths: vec!["/api".to_string()],
            upstreams: vec![ant_gateway_config::route::Upstream {
                host: "antworker003.hosts.typesofants.org".to_string(),
                port: 3232,
            }],
            ..gateway_route("ant-host-agent", "beta.typesofants.org")
        }]
    );
}

/// The environments share the gateway: deploying beta leaves prod's routes of the same project.
#[test]
#[traced_test]
async fn dispatch_route_proxy_update_in_beta_keeps_prods_routes() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = site_revision(&fixture).await;
    for environment in ["prod", "beta"] {
        dispatch(
            fixture.state.clone(),
            route_dispatch_in(
                "route_proxy_update",
                &revision_id,
                DispatchDirection::Deploy,
                environment,
            ),
        )
        .await
        .unwrap();
    }

    let mut domains: Vec<String> = fixture
        .ant_gateway_config_state
        .routes()
        .await
        .into_iter()
        .map(|r| r.domain)
        .collect();
    domains.sort();
    assert_eq!(domains, vec!["beta.typesofants.org", "typesofants.org"]);
}

/// Rolling back past a project's first revision leaves it without routes.
#[test]
#[traced_test]
async fn dispatch_route_proxy_update_unwind_without_previous_revision_removes_the_routes() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = routed_revision(&fixture).await;
    dispatch(
        fixture.state.clone(),
        route_dispatch(
            "route_proxy_update",
            &revision_id,
            DispatchDirection::Deploy,
        ),
    )
    .await
    .unwrap();

    dispatch(
        fixture.state.clone(),
        route_dispatch(
            "route_proxy_update",
            &revision_id,
            DispatchDirection::Unwind {
                restore_revision_id: None,
            },
        ),
    )
    .await
    .unwrap();

    assert!(fixture.ant_gateway_config_state.routes().await.is_empty());
}

/// A project whose anthill.json has routes gets both route steps in its pipeline.
#[test]
#[traced_test]
async fn service_artifact_returns_200_routed_project_gets_route_steps() {
    let fixture = Fixture::new(function_name!()).await;

    routed_revision(&fixture).await;

    let pipelines = fixture
        .state
        .engine
        .active_pipelines("ant-host-agent")
        .await
        .unwrap();
    assert_eq!(pipelines.len(), 1);
    let nodes = fixture
        .state
        .engine
        .nodes(&pipelines[0].pipeline_id)
        .await
        .unwrap();
    assert!(
        nodes.iter().any(|n| n.event.contains("route_proxy_update"))
            && nodes.iter().any(|n| n.event.contains("route_dns_update")),
        "no route steps in {:?}",
        nodes.iter().map(|n| &n.event).collect::<Vec<_>>()
    );
}

/// A postgres project (archetype postgres in its anthill.json) gets a migration step in each
/// environment a host runs it in, beta and prod in the test services.json.
#[test]
#[traced_test]
async fn service_artifact_returns_200_database_project_gets_migration_steps() {
    let fixture = Fixture::new(function_name!()).await;
    for env in ["beta", "prod"] {
        fixture.secret(env, "jwt", b"x");
    }

    revision_of_archive(&fixture, "ant-host-agent-database-v1", b"hunter2").await;

    let pipelines = fixture
        .state
        .engine
        .active_pipelines("ant-host-agent")
        .await
        .unwrap();
    assert_eq!(pipelines.len(), 1);
    let nodes = fixture
        .state
        .engine
        .nodes(&pipelines[0].pipeline_id)
        .await
        .unwrap();
    let migrations = nodes
        .iter()
        .filter(|n| n.event.contains("database_migration"))
        .count();
    assert_eq!(
        migrations,
        2,
        "{:?}",
        nodes.iter().map(|n| &n.event).collect::<Vec<_>>()
    );
}

/// The database over TLS as the role `identity`'s certificate names, as a fleet's client logs in.
async fn connect_as(db: &TestDatabase, identity: &std::path::Path) -> tokio_postgres::Client {
    let files = ant_library::tls::Files::new(identity);
    let (client, connection) = tokio_postgres::Config::new()
        .host("service.ant-host-agent.prod")
        .hostaddr(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))
        .port(db.config.port)
        .user(&files.name().unwrap())
        .dbname(&db.config.database_name)
        .ssl_mode(tokio_postgres::config::SslMode::Require)
        .connect(
            ant_library::tls::PostgresClient::new(files)
                .connector()
                .unwrap(),
        )
        .await
        .unwrap();
    tokio::spawn(connection);
    client
}

/// The step migrates the database Consul has for the project in the environment, over TLS as
/// ant-zookeeper, acting as the database's owner, whatever its name: one made before every owner
/// was postgres keeps its own until its entrypoint renames it. It keeps a role for each of the
/// database's tls.callers in the environment: one that reads and writes every table, and none for
/// a caller taken out of them.
#[test]
#[traced_test]
async fn dispatch_database_migration_migrates_the_database_registered_in_consul() {
    let fixture = Fixture::new(function_name!()).await;
    let identity = fixture.ca.issue("service.ant-host-agent.prod");
    let db = TestDatabase::serving_tls("ant-host-agent", identity.path()).await;
    let database = ant_base_db::state::Database {
        host: db.config.host.clone(),
        port: db.config.port,
        name: db.config.database_name.clone(),
        user: db.config.database_user.clone(),
    };
    ant_base_db::admin::admit_zookeeper(&database)
        .await
        .unwrap();
    {
        let (owner, connection) = database
            .config(&database.user)
            .connect(tokio_postgres::NoTls)
            .await
            .unwrap();
        tokio::spawn(connection);
        owner
            .batch_execute(&format!(
                "create role \"old-owner\" superuser;
                 alter database {} owner to \"old-owner\";
                 grant \"old-owner\" to \"{}\";",
                database.name,
                ant_library::identity::zookeeper_name()
            ))
            .await
            .unwrap();
    }
    // ant-who-tweets was a caller once: it's out of the revision's tls.callers.
    db.admit("service.ant-who-tweets.prod").await;
    // The artifact's upload checks every environment that runs it has its secrets.
    for env in ["beta", "prod"] {
        fixture.secret(env, "jwt", b"x");
    }
    fixture
        .ant_host_agent_state
        .sd
        .register_local_service(
            "ant-host-agent",
            db.config.port,
            Role::Prod,
            Registration {
                archetype: Some("postgres"),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let revision_id = revision_of_archive(&fixture, "ant-host-agent-database-v1", b"hunter2").await;

    dispatch(
        fixture.state.clone(),
        Dispatch {
            direction: DispatchDirection::Deploy,
            revision_id: revision_id.clone(),
            node: Node {
                node_id: "test-node-migration".to_string(),
                revision_id,
                event: serde_json::json!({
                    "type": "database_migration",
                    "service_id": "ant-host-agent",
                    "environment": "prod",
                })
                .to_string(),
                state: "executable".to_string(),
                resource_key: None,
            },
        },
    )
    .await
    .unwrap();

    let on_the_web = connect_as(&db, fixture.ca.issue("service.ant-on-the-web.prod").path()).await;
    on_the_web
        .execute(
            "insert into migration (migration_label) values ('written by a caller')",
            &[],
        )
        .await
        .unwrap();
    let row = on_the_web
        .query_one(
            "select array_agg(migration_label order by migration_seq)::text[],
                    (select tableowner::text from pg_tables where tablename = 'migration'),
                    exists (select 1 from pg_roles where rolname = 'service.ant-who-tweets.prod')
             from migration",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        row.get::<_, Vec<String>>(0),
        vec![
            "bootstrap".to_string(),
            "as old-owner".to_string(),
            "written by a caller".to_string()
        ]
    );
    assert_eq!(row.get::<_, String>(1), "old-owner");
    assert!(!row.get::<_, bool>(2));
}

/// A revision whose anthill.json has observability.log_metrics, alerts and metrics_scrape_jobs.
async fn observability_revision(fixture: &Fixture) -> String {
    revision_of_archive(fixture, "ant-host-agent-observability-v1", b"hunter2").await
}

const LOG_METRICS_KEY: &str = "typesofants/observability/log_metrics/prod/ant-host-agent";

fn log_metrics_dispatch(revision_id: &str, direction: DispatchDirection) -> Dispatch {
    Dispatch {
        direction,
        revision_id: revision_id.to_string(),
        node: Node {
            node_id: "test-node-log-metrics".to_string(),
            revision_id: revision_id.to_string(),
            event: serde_json::json!({
                "type": "observability_log_metrics",
                "service_id": "ant-host-agent",
                "environment": "prod",
            })
            .to_string(),
            state: "executable".to_string(),
            resource_key: None,
        },
    }
}

/// The project's log metrics go to Consul for its role, read only from that role's logs.
#[test]
#[traced_test]
async fn dispatch_observability_log_metrics_puts_the_scoped_transforms_in_consul() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = observability_revision(&fixture).await;

    dispatch(
        fixture.state.clone(),
        log_metrics_dispatch(&revision_id, DispatchDirection::Deploy),
    )
    .await
    .unwrap();

    let value = fixture
        .state
        .consul
        .get(LOG_METRICS_KEY)
        .await
        .unwrap()
        .unwrap();
    assert_contains!(value, "\"prod_ant_host_agent_requests\": ");
    assert_contains!(value, "\"inputs\":[\"labeled_prod\"]");
    assert_contains!(value, "\"metrics_prod_ant_host_agent\": ");
    assert_contains!(value, "\"role\":\"prod\"");
}

/// A revision that no longer declares log metrics takes the previous ones away.
#[test]
#[traced_test]
async fn dispatch_observability_log_metrics_removes_what_the_manifest_dropped() {
    let fixture = Fixture::new(function_name!()).await;
    fixture
        .state
        .consul
        .put(LOG_METRICS_KEY, "\"prod_old\": {}\n")
        .await
        .unwrap();
    let dropping = revision_with_secret(&fixture, b"hunter2").await;

    dispatch(
        fixture.state.clone(),
        log_metrics_dispatch(&dropping, DispatchDirection::Deploy),
    )
    .await
    .unwrap();

    assert_eq!(
        fixture.state.consul.get(LOG_METRICS_KEY).await.unwrap(),
        None
    );
}

/// Rolling back the project's first revision leaves no log metrics behind.
#[test]
#[traced_test]
async fn dispatch_observability_log_metrics_unwind_without_previous_revision_removes_them() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = observability_revision(&fixture).await;
    fixture
        .state
        .consul
        .put(LOG_METRICS_KEY, "\"prod_old\": {}\n")
        .await
        .unwrap();

    dispatch(
        fixture.state.clone(),
        log_metrics_dispatch(
            &revision_id,
            DispatchDirection::Unwind {
                restore_revision_id: None,
            },
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        fixture.state.consul.get(LOG_METRICS_KEY).await.unwrap(),
        None
    );
}

/// A project whose anthill.json has observability gets its steps where the test services.json runs
/// it, beta and prod: log metrics in each environment, alerts and scrape jobs in prod only.
#[test]
#[traced_test]
async fn service_artifact_returns_200_observability_project_gets_observability_steps() {
    let fixture = Fixture::new(function_name!()).await;

    observability_revision(&fixture).await;

    let pipelines = fixture
        .state
        .engine
        .active_pipelines("ant-host-agent")
        .await
        .unwrap();
    let nodes = fixture
        .state
        .engine
        .nodes(&pipelines[0].pipeline_id)
        .await
        .unwrap();
    for (step, count) in [
        ("observability_log_metrics", 2),
        ("observability_alerts", 1),
        ("observability_metrics_scrape_jobs", 1),
    ] {
        let steps = nodes.iter().filter(|n| n.event.contains(step)).count();
        assert_eq!(
            steps,
            count,
            "{step}: {:?}",
            nodes.iter().map(|n| &n.event).collect::<Vec<_>>()
        );
    }
}

const ALERTS_KEY: &str = "typesofants/observability/alerts/prod/ant-host-agent";

fn alerts_dispatch(revision_id: &str, direction: DispatchDirection) -> Dispatch {
    Dispatch {
        direction,
        revision_id: revision_id.to_string(),
        node: Node {
            node_id: "test-node-alerts".to_string(),
            revision_id: revision_id.to_string(),
            event: serde_json::json!({
                "type": "observability_alerts",
                "service_id": "ant-host-agent",
                "environment": "prod",
            })
            .to_string(),
            state: "executable".to_string(),
            resource_key: None,
        },
    }
}

/// The project's alert rules go to Consul, its groups named after it.
#[test]
#[traced_test]
async fn dispatch_observability_alerts_puts_the_rules_in_consul() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = observability_revision(&fixture).await;

    dispatch(
        fixture.state.clone(),
        alerts_dispatch(&revision_id, DispatchDirection::Deploy),
    )
    .await
    .unwrap();

    let value = fixture.state.consul.get(ALERTS_KEY).await.unwrap().unwrap();
    assert_contains!(value, "\"name\":\"ant-host-agent/host-agent\"");
    assert_contains!(value, "\"alert\":\"ant-host-agent.down\"");
}

/// A project that became global infrastructure puts its alerts under infra, and its key from its
/// environment goes: Prometheus refuses the same group twice.
#[test]
#[traced_test]
async fn dispatch_observability_alerts_moves_them_with_the_projects_role() {
    let fixture = Fixture::new(function_name!()).await;
    fixture
        .state
        .consul
        .put(
            ALERTS_KEY,
            "- {\"name\": \"ant-host-agent/host-agent\", \"rules\": []}\n",
        )
        .await
        .unwrap();
    let revision_id = revision_of_archive(
        &fixture,
        "ant-host-agent-infra-observability-v1",
        b"hunter2",
    )
    .await;

    dispatch(
        fixture.state.clone(),
        alerts_dispatch(&revision_id, DispatchDirection::Deploy),
    )
    .await
    .unwrap();

    assert_eq!(fixture.state.consul.get(ALERTS_KEY).await.unwrap(), None);
    let value = fixture
        .state
        .consul
        .get("typesofants/observability/alerts/infra/ant-host-agent")
        .await
        .unwrap()
        .unwrap();
    assert_contains!(value, "\"name\":\"ant-host-agent/host-agent\"");
}

/// A revision that no longer declares alerts takes the previous ones away.
#[test]
#[traced_test]
async fn dispatch_observability_alerts_removes_what_the_manifest_dropped() {
    let fixture = Fixture::new(function_name!()).await;
    fixture
        .state
        .consul
        .put(
            ALERTS_KEY,
            "- {\"name\": \"ant-host-agent/old\", \"rules\": []}\n",
        )
        .await
        .unwrap();
    let dropping = revision_with_secret(&fixture, b"hunter2").await;

    dispatch(
        fixture.state.clone(),
        alerts_dispatch(&dropping, DispatchDirection::Deploy),
    )
    .await
    .unwrap();

    assert_eq!(fixture.state.consul.get(ALERTS_KEY).await.unwrap(), None);
}

/// Rolling back the project's first revision leaves no alerts behind.
#[test]
#[traced_test]
async fn dispatch_observability_alerts_unwind_without_previous_revision_removes_them() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = observability_revision(&fixture).await;
    fixture
        .state
        .consul
        .put(
            ALERTS_KEY,
            "- {\"name\": \"ant-host-agent/old\", \"rules\": []}\n",
        )
        .await
        .unwrap();

    dispatch(
        fixture.state.clone(),
        alerts_dispatch(
            &revision_id,
            DispatchDirection::Unwind {
                restore_revision_id: None,
            },
        ),
    )
    .await
    .unwrap();

    assert_eq!(fixture.state.consul.get(ALERTS_KEY).await.unwrap(), None);
}

const METRICS_SCRAPE_JOBS_KEY: &str =
    "typesofants/observability/metrics_scrape_jobs/prod/ant-host-agent";

fn metrics_scrape_jobs_dispatch(revision_id: &str, direction: DispatchDirection) -> Dispatch {
    Dispatch {
        direction,
        revision_id: revision_id.to_string(),
        node: Node {
            node_id: "test-node-metrics-scrape-jobs".to_string(),
            revision_id: revision_id.to_string(),
            event: serde_json::json!({
                "type": "observability_metrics_scrape_jobs",
                "service_id": "ant-host-agent",
                "environment": "prod",
            })
            .to_string(),
            state: "executable".to_string(),
            resource_key: None,
        },
    }
}

/// The project's scrape jobs go to Consul as it wrote them, for ant-monitor to fill in its own
/// Consul agent.
#[test]
#[traced_test]
async fn dispatch_observability_metrics_scrape_jobs_puts_the_jobs_in_consul() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = observability_revision(&fixture).await;

    dispatch(
        fixture.state.clone(),
        metrics_scrape_jobs_dispatch(&revision_id, DispatchDirection::Deploy),
    )
    .await
    .unwrap();

    let value = fixture
        .state
        .consul
        .get(METRICS_SCRAPE_JOBS_KEY)
        .await
        .unwrap()
        .unwrap();
    assert_contains!(value, "job_name: \"ant-host-agent probes\"");
    assert_contains!(value, "server: \"${CONSUL_ADDRESS}\"");
}

/// A revision that no longer declares scrape jobs takes the previous ones away.
#[test]
#[traced_test]
async fn dispatch_observability_metrics_scrape_jobs_removes_what_the_manifest_dropped() {
    let fixture = Fixture::new(function_name!()).await;
    fixture
        .state
        .consul
        .put(
            METRICS_SCRAPE_JOBS_KEY,
            "scrape_configs:\n  - job_name: ant-host-agent\n",
        )
        .await
        .unwrap();
    let dropping = revision_with_secret(&fixture, b"hunter2").await;

    dispatch(
        fixture.state.clone(),
        metrics_scrape_jobs_dispatch(&dropping, DispatchDirection::Deploy),
    )
    .await
    .unwrap();

    assert_eq!(
        fixture
            .state
            .consul
            .get(METRICS_SCRAPE_JOBS_KEY)
            .await
            .unwrap(),
        None
    );
}

/// Every record in the zone, as (name, content, proxied).
async fn dns_records(fixture: &Fixture) -> Vec<(String, RecordContent, bool)> {
    let mut records: Vec<(String, RecordContent, bool)> = fixture
        .state
        .dns
        .lock()
        .await
        .list_records()
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.name, r.content, r.proxied))
        .collect();
    records.sort_by(|a, b| a.0.cmp(&b.0));
    records
}

async fn create_record(fixture: &Fixture, name: &str, content: RecordContent) {
    fixture
        .state
        .dns
        .lock()
        .await
        .create_record(name, content, false)
        .await
        .unwrap();
}

/// An internal route's name points at "the gateway", whose own record is the only one naming the
/// host. Both carry markers that say the route steps own them.
#[test]
#[traced_test]
async fn dispatch_route_dns_update_points_internal_routes_at_the_gateway() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = routed_revision(&fixture).await;

    dispatch(
        fixture.state.clone(),
        route_dispatch("route_dns_update", &revision_id, DispatchDirection::Deploy),
    )
    .await
    .unwrap();

    assert_eq!(
        dns_records(&fixture).await,
        vec![
            (
                "_ant-route._gateway.typesofants.org".to_string(),
                RecordContent::Txt("gateway env=prod".to_string()),
                false
            ),
            (
                "_ant-route.ant-host-agent.typesofants.org".to_string(),
                RecordContent::Txt("project=ant-host-agent env=prod".to_string()),
                false
            ),
            (
                "_gateway.typesofants.org".to_string(),
                RecordContent::Cname("antworker002.hosts.typesofants.org".to_string()),
                false
            ),
            (
                "ant-host-agent.typesofants.org".to_string(),
                RecordContent::Cname("_gateway.typesofants.org".to_string()),
                false
            ),
        ]
    );
}

/// Beta's internal names point at the one gateway too, through the gateway's own name.
#[test]
#[traced_test]
async fn dispatch_route_dns_update_points_beta_internal_routes_at_the_one_gateway() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = routed_revision(&fixture).await;

    dispatch(
        fixture.state.clone(),
        route_dispatch_in(
            "route_dns_update",
            &revision_id,
            DispatchDirection::Deploy,
            "beta",
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        dns_records(&fixture).await,
        vec![
            (
                "_ant-route._gateway.typesofants.org".to_string(),
                RecordContent::Txt("gateway env=prod".to_string()),
                false
            ),
            (
                "_ant-route.ant-host-agent.beta.typesofants.org".to_string(),
                RecordContent::Txt("project=ant-host-agent env=beta".to_string()),
                false
            ),
            (
                "_gateway.typesofants.org".to_string(),
                RecordContent::Cname("antworker002.hosts.typesofants.org".to_string()),
                false
            ),
            (
                "ant-host-agent.beta.typesofants.org".to_string(),
                RecordContent::Cname("_gateway.typesofants.org".to_string()),
                false
            ),
        ]
    );
}

/// A name with records the route steps didn't make, like www or ip, is never touched.
#[test]
#[traced_test]
async fn dispatch_route_dns_update_refuses_a_name_it_does_not_own() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = routed_revision(&fixture).await;
    create_record(
        &fixture,
        "ant-host-agent.typesofants.org",
        RecordContent::Cname("somewhere.else".to_string()),
    )
    .await;

    let result = dispatch(
        fixture.state.clone(),
        route_dispatch("route_dns_update", &revision_id, DispatchDirection::Deploy),
    )
    .await;

    assert!(result.is_err());
    assert_eq!(
        dns_records(&fixture).await,
        vec![(
            "ant-host-agent.typesofants.org".to_string(),
            RecordContent::Cname("somewhere.else".to_string()),
            false
        )]
    );
}

/// typesofants.org's records are kept by hand and by ant-naming-domains, with mail records next to
/// them. A route with external DNS leaves them exactly as they are.
#[test]
#[traced_test]
async fn dispatch_route_dns_update_leaves_external_names_alone() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = site_revision(&fixture).await;
    for content in [
        RecordContent::Cname("prod-v2.typesofants.org".to_string()),
        RecordContent::Txt("v=spf1 -all".to_string()),
    ] {
        create_record(&fixture, "typesofants.org", content).await;
    }
    let before = dns_records(&fixture).await;

    dispatch(
        fixture.state.clone(),
        route_dispatch("route_dns_update", &revision_id, DispatchDirection::Deploy),
    )
    .await
    .unwrap();

    assert_eq!(dns_records(&fixture).await, before);
}

/// The project's names its manifest dropped go, other projects' names stay.
#[test]
#[traced_test]
async fn dispatch_route_dns_update_removes_names_the_manifest_dropped() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = routed_revision(&fixture).await;
    for (project, name) in [
        ("ant-host-agent", "old-ant-host-agent.typesofants.org"),
        ("ant-monitor", "ant-monitor.typesofants.org"),
    ] {
        create_record(
            &fixture,
            &format!("_ant-route.{name}"),
            RecordContent::Txt(format!("project={project} env=prod")),
        )
        .await;
        create_record(
            &fixture,
            name,
            RecordContent::Cname("ip.typesofants.org".to_string()),
        )
        .await;
    }

    dispatch(
        fixture.state.clone(),
        route_dispatch("route_dns_update", &revision_id, DispatchDirection::Deploy),
    )
    .await
    .unwrap();

    let names: Vec<String> = dns_records(&fixture)
        .await
        .into_iter()
        .map(|r| r.0)
        .collect();
    assert_eq!(
        names,
        vec![
            "_ant-route._gateway.typesofants.org",
            "_ant-route.ant-host-agent.typesofants.org",
            "_ant-route.ant-monitor.typesofants.org",
            "_gateway.typesofants.org",
            "ant-host-agent.typesofants.org",
            "ant-monitor.typesofants.org",
        ]
    );
}

/// Rolling back past a project's first revision removes its names. The gateway's name is shared,
/// it stays.
#[test]
#[traced_test]
async fn dispatch_route_dns_update_unwind_without_previous_revision_removes_the_names() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = routed_revision(&fixture).await;
    dispatch(
        fixture.state.clone(),
        route_dispatch("route_dns_update", &revision_id, DispatchDirection::Deploy),
    )
    .await
    .unwrap();

    dispatch(
        fixture.state.clone(),
        route_dispatch(
            "route_dns_update",
            &revision_id,
            DispatchDirection::Unwind {
                restore_revision_id: None,
            },
        ),
    )
    .await
    .unwrap();

    let names: Vec<String> = dns_records(&fixture)
        .await
        .into_iter()
        .map(|r| r.0)
        .collect();
    assert_eq!(
        names,
        vec![
            "_ant-route._gateway.typesofants.org",
            "_gateway.typesofants.org"
        ]
    );
}

/// _gateway.typesofants.org made by hand isn't taken over, and nothing points at it.
#[test]
#[traced_test]
async fn dispatch_route_dns_update_refuses_a_gateway_name_it_does_not_own() {
    let fixture = Fixture::new(function_name!()).await;
    let revision_id = routed_revision(&fixture).await;
    create_record(
        &fixture,
        "_gateway.typesofants.org",
        RecordContent::Cname("somewhere.else".to_string()),
    )
    .await;

    let result = dispatch(
        fixture.state.clone(),
        route_dispatch("route_dns_update", &revision_id, DispatchDirection::Deploy),
    )
    .await;

    assert!(result.is_err());
    let names: Vec<String> = dns_records(&fixture)
        .await
        .into_iter()
        .map(|r| r.0)
        .collect();
    assert_eq!(names, vec!["_gateway.typesofants.org"]);
}
