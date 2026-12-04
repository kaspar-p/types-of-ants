use ant_library::services::ServiceEnv;

use crate::pipeline::deployment_event::DeploymentEvent;
use crate::pipeline::resource_key::{DeploymentResource, Identifier};
use crate::pipeline_engine::engine::PipelineEngine;
use crate::pipeline_engine::node::{NodeOptions, NodeSpec};

pub struct ProjectConfig {
    pub project_id: String,
    pub has_database: bool,
    pub has_routes: bool,
    pub has_alerts: bool,
    pub has_log_rules: bool,
    /// Runs on every host for the whole fleet (anthill.json `cluster: global_infrastructure`).
    /// Hosts deploy all at once and a failure doesn't unwind the others.
    pub global_infrastructure: bool,
    pub beta_hosts: Vec<String>,
    pub prod_hosts: Vec<String>,
}

fn id(s: &str) -> Identifier {
    Identifier::new(s).unwrap()
}

fn node(
    event: DeploymentEvent,
    resource: Option<DeploymentResource>,
    options: NodeOptions,
) -> NodeSpec {
    NodeSpec {
        event: serde_json::to_string(&event).unwrap(),
        mutates: resource.map(|r| r.to_string()),
        options,
    }
}

fn no_unwind() -> NodeOptions {
    NodeOptions {
        unwind_on_failure: false,
        ..NodeOptions::default()
    }
}

/// Returns a vector-of-vectors of the IDs passed in, e.g.
/// [[1], [2, 3], [4, 5, 6]] for IDs 1 through 6.
fn wave_layout(ids: &[String]) -> Vec<Vec<&String>> {
    let sizes = [1, 2, 4];
    let mut waves = vec![];
    let mut cursor = 0;
    let mut size_idx = 0;

    loop {
        let chunk_size = if size_idx < sizes.len() {
            sizes[size_idx]
        } else {
            4
        };

        let mut wave = vec![];
        for _ in 0..chunk_size {
            if cursor >= ids.len() {
                if !wave.is_empty() {
                    waves.push(wave);
                }
                return waves;
            }
            wave.push(&ids[cursor]);
            cursor += 1;
        }

        waves.push(wave);
        size_idx += 1;
    }
}

pub async fn build_dag(
    engine: &PipelineEngine,
    revision_id: &str,
    config: &ProjectConfig,
) -> Result<String, anyhow::Error> {
    let pipeline_id = engine
        .create_pipeline(&config.project_id, revision_id)
        .await?;

    let mut beta_terminal_nodes = vec![];

    if !config.beta_hosts.is_empty() {
        beta_terminal_nodes = build_env_dag(
            engine,
            &pipeline_id,
            config,
            ServiceEnv::Beta,
            &config.beta_hosts,
            vec![],
        )
        .await?;
    }

    if !config.prod_hosts.is_empty() {
        let prod_predecessors = if beta_terminal_nodes.is_empty() {
            vec![]
        } else {
            let gate = engine
                .add_node(
                    &pipeline_id,
                    node(
                        DeploymentEvent::EnvironmentGate {
                            from: ServiceEnv::Beta.to_string(),
                            to: ServiceEnv::Prod.to_string(),
                        },
                        None,
                        NodeOptions {
                            is_unwind_boundary: true,
                            unwind_on_failure: false,
                        },
                    ),
                )
                .await?;
            for prev in &beta_terminal_nodes {
                engine.add_edge(prev, &gate).await?;
            }
            vec![gate]
        };

        build_env_dag(
            engine,
            &pipeline_id,
            config,
            ServiceEnv::Prod,
            &config.prod_hosts,
            prod_predecessors,
        )
        .await?;
    }

    engine.seal(&pipeline_id).await?;

    Ok(pipeline_id)
}

/// One host's steps, in order: replicate, push secrets, deploy, verify.
async fn host_steps(
    engine: &PipelineEngine,
    pipeline_id: &str,
    host: &String,
    config: &ProjectConfig,
    environment: &ServiceEnv,

    unwind_on_failure: bool,
) -> Result<[String; 4], anyhow::Error> {
    let resource = Some(DeploymentResource::HostService {
        host_id: id(host),
        service_id: id(&config.project_id),
    });

    let replicate = engine
        .add_node(
            pipeline_id,
            node(
                DeploymentEvent::ArtifactReplication {
                    host_id: host.clone(),
                    service_id: config.project_id.clone(),
                    environment: environment.to_string(),
                },
                resource.clone(),
                no_unwind(),
            ),
        )
        .await?;

    let push_secrets = engine
        .add_node(
            pipeline_id,
            node(
                DeploymentEvent::SecretPush {
                    host_id: host.clone(),
                    service_id: config.project_id.clone(),
                    environment: environment.to_string(),
                },
                resource.clone(),
                no_unwind(),
            ),
        )
        .await?;

    let deploy = engine
        .add_node(
            pipeline_id,
            node(
                DeploymentEvent::HostDeployment {
                    host_id: host.clone(),
                    service_id: config.project_id.clone(),
                    environment: environment.to_string(),
                },
                resource.clone(),
                NodeOptions {
                    unwind_on_failure,
                    ..Default::default()
                },
            ),
        )
        .await?;

    let verify = engine
        .add_node(
            pipeline_id,
            node(
                DeploymentEvent::DeploymentVerification {
                    host_id: host.clone(),
                    service_id: config.project_id.clone(),
                    environment: environment.to_string(),
                },
                resource,
                NodeOptions {
                    unwind_on_failure,
                    ..Default::default()
                },
            ),
        )
        .await?;

    Ok([replicate, push_secrets, deploy, verify])
}

async fn build_env_dag(
    engine: &PipelineEngine,
    pipeline_id: &str,
    config: &ProjectConfig,
    environment: ServiceEnv,
    hosts: &[String],
    previous_node_ids: Vec<String>,
) -> Result<Vec<String>, anyhow::Error> {
    let mut chain_tip: Vec<String> = previous_node_ids;

    if config.has_alerts {
        let n = engine
            .add_node(
                pipeline_id,
                node(
                    DeploymentEvent::AlertConfiguration {
                        service_id: config.project_id.clone(),
                        environment: environment.to_string(),
                    },
                    Some(DeploymentResource::AlertRules {
                        service_id: id(&config.project_id),
                    }),
                    no_unwind(),
                ),
            )
            .await?;
        for prev in &chain_tip {
            engine.add_edge(prev, &n).await?;
        }
        chain_tip = vec![n];
    }

    if config.has_log_rules {
        let mut log_rule_nodes = vec![];
        for host in hosts {
            let n = engine
                .add_node(
                    pipeline_id,
                    node(
                        DeploymentEvent::LogRuleConfiguration {
                            host_id: host.clone(),
                            service_id: config.project_id.clone(),
                        },
                        Some(DeploymentResource::LogRules {
                            host_id: id(host),
                            service_id: id(&config.project_id),
                        }),
                        no_unwind(),
                    ),
                )
                .await?;
            for prev in &chain_tip {
                engine.add_edge(prev, &n).await?;
            }
            log_rule_nodes.push(n);
        }
        chain_tip = log_rule_nodes;
    }

    let (waves, unwind_on_failure) = if config.global_infrastructure {
        (vec![hosts.iter().collect()], false)
    } else {
        (wave_layout(hosts), true)
    };

    for wave in waves {
        let mut wave_terminal_nodes = vec![];

        for host in wave {
            let [replicate, push_secrets, deploy, verify] = host_steps(
                engine,
                pipeline_id,
                host,
                config,
                &environment,
                unwind_on_failure,
            )
            .await?;

            for prev in &chain_tip {
                engine.add_edge(prev, &replicate).await?;
            }
            engine.add_edge(&replicate, &push_secrets).await?;
            engine.add_edge(&push_secrets, &deploy).await?;
            engine.add_edge(&deploy, &verify).await?;

            wave_terminal_nodes.push(verify);
        }

        chain_tip = wave_terminal_nodes;
    }

    // Once per environment, after its host runs the new version: a migration may need what that
    // version brings, and a new database's container applies every migration itself on first start,
    // leaving none pending. Forward only, an unwind leaves applied migrations in place.
    if config.has_database {
        let n = engine
            .add_node(
                pipeline_id,
                node(
                    DeploymentEvent::DatabaseMigration {
                        service_id: config.project_id.clone(),
                        environment: environment.to_string(),
                    },
                    Some(DeploymentResource::DatabaseMigration {
                        service_id: id(&config.project_id),
                        environment: id(&environment.to_string()),
                    }),
                    no_unwind(),
                ),
            )
            .await?;
        for prev in &chain_tip {
            engine.add_edge(prev, &n).await?;
        }
        chain_tip = vec![n];
    }

    // Last: the gateway only sends traffic to hosts that already serve the new version, and DNS
    // only points at the gateway once it serves the name. Separate steps, separate failures: the
    // gateway and Cloudflare.
    if config.has_routes {
        let proxy = engine
            .add_node(
                pipeline_id,
                node(
                    DeploymentEvent::RouteProxyUpdate {
                        service_id: config.project_id.clone(),
                        environment: environment.to_string(),
                    },
                    Some(DeploymentResource::GatewayRouting {
                        environment: id(&environment.to_string()),
                    }),
                    no_unwind(),
                ),
            )
            .await?;
        for prev in &chain_tip {
            engine.add_edge(prev, &proxy).await?;
        }

        let dns = engine
            .add_node(
                pipeline_id,
                node(
                    DeploymentEvent::RouteDnsUpdate {
                        service_id: config.project_id.clone(),
                        environment: environment.to_string(),
                    },
                    Some(DeploymentResource::RouteDns {
                        environment: id(&environment.to_string()),
                    }),
                    no_unwind(),
                ),
            )
            .await?;
        engine.add_edge(&proxy, &dns).await?;
        chain_tip = vec![dns];
    }

    Ok(chain_tip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ant_library::db::TypesOfAntsDatabase;
    use ant_library_test::db::TestDatabase;
    use ant_zookeeper_db::AntZooStorageClient;
    use tracing_test::traced_test;

    struct Fixture {
        engine: PipelineEngine,
        db: AntZooStorageClient,
        _guard: TestDatabase,
    }

    impl Fixture {
        async fn new() -> Self {
            let guard = TestDatabase::new("ant-zookeeper-db").await;
            let db = AntZooStorageClient::connect(&guard.config).await.unwrap();
            let engine = PipelineEngine::new(db.pool()).await.unwrap();
            Fixture {
                engine,
                db,
                _guard: guard,
            }
        }
    }

    fn events(nodes: &[crate::pipeline_engine::engine::Node]) -> Vec<DeploymentEvent> {
        nodes
            .iter()
            .map(|n| serde_json::from_str(&n.event).unwrap())
            .collect()
    }

    #[tokio::test]
    #[traced_test]
    async fn dag_simple_binary_beta_and_prod() {
        let f = Fixture::new().await;
        let rev = f.db.create_revision("ant-on-the-web").await.unwrap();

        let config = ProjectConfig {
            project_id: "ant-on-the-web".to_string(),
            has_database: false,
            has_routes: false,
            has_alerts: false,
            has_log_rules: false,
            global_infrastructure: false,
            beta_hosts: vec!["w2".to_string()],
            prod_hosts: vec!["w1".to_string(), "w3".to_string(), "w4".to_string()],
        };

        let pipeline_id = build_dag(&f.engine, &rev, &config).await.unwrap();

        let nodes = f.engine.nodes(&pipeline_id).await.unwrap();
        let edges = f.engine.edges(&pipeline_id).await.unwrap();

        // Beta: 1 host × 4 nodes = 4
        // Gate: 1
        // Prod: 3 hosts in waves [1, 2] × 4 nodes = 12
        // Total: 17 nodes
        assert_eq!(nodes.len(), 17);

        // Beta's host steps are a chain
        let beta_events: Vec<_> = events(&nodes)
            .into_iter()
            .filter(|e| match e {
                DeploymentEvent::ArtifactReplication { host_id, .. }
                | DeploymentEvent::HostDeployment { host_id, .. }
                | DeploymentEvent::DeploymentVerification { host_id, .. } => host_id == "w2",
                _ => false,
            })
            .collect();
        assert_eq!(beta_events.len(), 3);

        // Prod wave 1 has 1 host, wave 2 has 2 hosts
        let prod_events: Vec<_> = events(&nodes)
            .into_iter()
            .filter(|e| match e {
                DeploymentEvent::ArtifactReplication { host_id, .. }
                | DeploymentEvent::HostDeployment { host_id, .. }
                | DeploymentEvent::DeploymentVerification { host_id, .. } => host_id != "w2",
                _ => false,
            })
            .collect();
        assert_eq!(prod_events.len(), 9);

        // Edges: beta has 2 internal + prod wave structure
        assert!(edges.len() > 0);

        // Beta verify → gate → prod wave 1 replicate (sequential environments)
        let beta_verify_id = nodes
            .iter()
            .find(|n| n.event.contains("deployment_verification") && n.event.contains("w2"))
            .unwrap();
        let gate_id = nodes
            .iter()
            .find(|n| n.event.contains("environment_gate"))
            .unwrap();
        let prod_first_replicate = nodes
            .iter()
            .find(|n| n.event.contains("artifact_replication") && n.event.contains("w1"))
            .unwrap();
        assert!(edges.iter().any(|e| {
            e.from_node_id == beta_verify_id.node_id && e.to_node_id == gate_id.node_id
        }));
        assert!(edges.iter().any(|e| {
            e.from_node_id == gate_id.node_id && e.to_node_id == prod_first_replicate.node_id
        }));
    }

    #[tokio::test]
    #[traced_test]
    async fn dag_with_database_migration() {
        let f = Fixture::new().await;
        let rev = f.db.create_revision("ant-data-farm").await.unwrap();

        let config = ProjectConfig {
            project_id: "ant-data-farm".to_string(),
            has_database: true,
            has_routes: false,
            has_alerts: false,
            has_log_rules: false,
            global_infrastructure: false,
            beta_hosts: vec!["w2".to_string()],
            prod_hosts: vec!["w1".to_string()],
        };

        let pipeline_id = build_dag(&f.engine, &rev, &config).await.unwrap();

        let nodes = f.engine.nodes(&pipeline_id).await.unwrap();
        let edges = f.engine.edges(&pipeline_id).await.unwrap();

        let node_events = events(&nodes);

        // Should have 2 migration nodes (beta + prod)
        let migrations: Vec<_> = node_events
            .iter()
            .filter(|e| matches!(e, DeploymentEvent::DatabaseMigration { .. }))
            .collect();
        assert_eq!(migrations.len(), 2);

        // Each environment migrates once its database runs the new version, a migration may
        // need what that version brings. Beta migrates before it's promoted.
        let find = |ty: &str, env: &str| {
            nodes
                .iter()
                .find(|n| n.event.contains(ty) && n.event.contains(env))
                .unwrap()
                .node_id
                .clone()
        };
        let edge = |from: &str, to: &str| {
            edges
                .iter()
                .any(|e| e.from_node_id == from && e.to_node_id == to)
        };
        let beta_migration = find("database_migration", "beta");
        assert!(edge(&find("deployment_verification", "w2"), &beta_migration));
        assert!(edge(&beta_migration, &find("environment_gate", "")));
        assert!(edge(
            &find("deployment_verification", "w1"),
            &find("database_migration", "prod")
        ));
    }

    #[tokio::test]
    #[traced_test]
    async fn dag_with_all_config_and_database() {
        let f = Fixture::new().await;
        let rev = f.db.create_revision("ant-on-the-web").await.unwrap();

        let config = ProjectConfig {
            project_id: "ant-on-the-web".to_string(),
            has_database: true,
            has_routes: true,
            has_alerts: true,
            has_log_rules: true,
            global_infrastructure: false,
            beta_hosts: vec!["w2".to_string()],
            prod_hosts: vec!["w1".to_string()],
        };

        let pipeline_id = build_dag(&f.engine, &rev, &config).await.unwrap();

        let nodes = f.engine.nodes(&pipeline_id).await.unwrap();
        let edges = f.engine.edges(&pipeline_id).await.unwrap();

        // Per env: alert_config → log_rule_config → host steps → db_migration
        //   → route_proxy_update → route_dns_update
        // Beta: 3 config + 4 host + 2 route = 9
        // Gate: 1
        // Prod: 3 config + 4 host + 2 route = 9
        // Total: 19
        assert_eq!(nodes.len(), 19);

        // Routes go out once the hosts serve the new version, and before beta is promoted.
        let find = |ty: &str, env: &str| {
            nodes
                .iter()
                .find(|n| n.event.contains(ty) && n.event.contains(env))
                .unwrap()
                .node_id
                .clone()
        };
        let edge = |from: &str, to: &str| {
            edges
                .iter()
                .any(|e| e.from_node_id == from && e.to_node_id == to)
        };
        // The gateway serves a name before DNS points at it.
        let beta_proxy = find("route_proxy_update", "beta");
        let beta_dns = find("route_dns_update", "beta");
        let beta_migration = find("database_migration", "beta");
        assert!(edge(&find("deployment_verification", "w2"), &beta_migration));
        assert!(edge(&beta_migration, &beta_proxy));
        assert!(edge(&beta_proxy, &beta_dns));
        assert!(edge(&beta_dns, &find("environment_gate", "")));
        assert!(edge(
            &find("alert_configuration", "beta"),
            &find("log_rule_configuration", "w2")
        ));
    }

    #[tokio::test]
    #[traced_test]
    async fn dag_prod_only_no_beta() {
        let f = Fixture::new().await;
        let rev = f.db.create_revision("ant-gateway").await.unwrap();

        let config = ProjectConfig {
            project_id: "ant-gateway".to_string(),
            has_database: false,
            has_routes: true,
            has_alerts: false,
            has_log_rules: false,
            global_infrastructure: false,
            beta_hosts: vec![],
            prod_hosts: vec!["w1".to_string()],
        };

        let pipeline_id = build_dag(&f.engine, &rev, &config).await.unwrap();

        let nodes = f.engine.nodes(&pipeline_id).await.unwrap();

        // 4 host nodes + route_proxy_update + route_dns_update = 6
        assert_eq!(nodes.len(), 6);

        // The hosts go first, the routes last.
        for route_step in ["route_proxy_update", "route_dns_update"] {
            let route_node = nodes.iter().find(|n| n.event.contains(route_step)).unwrap();
            assert_eq!(route_node.state, "pending");
        }
        let replicate = nodes
            .iter()
            .find(|n| n.event.contains("artifact_replication"))
            .unwrap();
        assert_eq!(replicate.state, "executable");
    }

    /// Global infrastructure runs on every host and doesn't serve users, so one broken host
    /// shouldn't hold up or roll back the others.
    #[tokio::test]
    #[traced_test]
    async fn dag_global_infrastructure_deploys_hosts_independently() {
        let f = Fixture::new().await;
        let rev =
            f.db.create_revision("ant-worker-node-metrics-exporter")
                .await
                .unwrap();

        let config = ProjectConfig {
            project_id: "ant-worker-node-metrics-exporter".to_string(),
            has_database: false,
            has_routes: false,
            has_alerts: false,
            has_log_rules: false,
            global_infrastructure: true,
            beta_hosts: vec![],
            prod_hosts: vec!["w1".to_string(), "w2".to_string(), "w3".to_string()],
        };

        let pipeline_id = build_dag(&f.engine, &rev, &config).await.unwrap();

        let nodes = f.engine.nodes(&pipeline_id).await.unwrap();
        let executable: Vec<_> = nodes.iter().filter(|n| n.state == "executable").collect();
        assert_eq!(
            executable.len(),
            3,
            "every host starts at once: {executable:?}"
        );

        f.engine
            .tick(|_| async { Err(anyhow::anyhow!("host is down")) })
            .await
            .unwrap()
            .join()
            .await
            .unwrap();

        let pipeline = f.engine.pipeline(&pipeline_id).await.unwrap().unwrap();
        assert_eq!(pipeline.state, "failed");
    }

    /// Secrets reach the host on their own, after the artifact and before the unit restarts with
    /// the new version.
    #[tokio::test]
    #[traced_test]
    async fn dag_pushes_secrets_between_replication_and_deployment() {
        let f = Fixture::new().await;
        let rev = f.db.create_revision("ant-on-the-web").await.unwrap();

        let config = ProjectConfig {
            project_id: "ant-on-the-web".to_string(),
            has_database: false,
            has_routes: false,
            has_alerts: false,
            has_log_rules: false,
            global_infrastructure: false,
            beta_hosts: vec![],
            prod_hosts: vec!["w1".to_string()],
        };

        let pipeline_id = build_dag(&f.engine, &rev, &config).await.unwrap();

        let nodes = f.engine.nodes(&pipeline_id).await.unwrap();
        let edges = f.engine.edges(&pipeline_id).await.unwrap();
        let find = |ty: &str| {
            nodes
                .iter()
                .find(|n| n.event.contains(&format!("\"type\":\"{ty}\"")))
                .unwrap_or_else(|| panic!("no {ty} node: {nodes:?}"))
                .node_id
                .clone()
        };
        let replicate = find("artifact_replication");
        let push = find("secret_push");
        let deploy = find("host_deployment");
        let edge = |from: &str, to: &str| {
            edges
                .iter()
                .any(|e| e.from_node_id == from && e.to_node_id == to)
        };

        assert!(edge(&replicate, &push));
        assert!(edge(&push, &deploy));
        assert!(!edge(&replicate, &deploy));
    }
}
