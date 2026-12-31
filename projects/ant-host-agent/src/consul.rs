use std::path::Path;

use ant_library::sd::{
    writer::{MetricsEndpoint, Registration},
    Role,
};
use anthill_manifest::{AnthillCluster, AnthillManifest};
use anyhow::Context;

use crate::state::AntHostAgentState;

/// The role a service registers with: "infra" for global_infrastructure projects, which serve
/// every environment, otherwise the environment its installation was built for.
pub fn role_for(manifest: &AnthillManifest, install_dir: &Path) -> Result<Role, anyhow::Error> {
    if matches!(manifest.cluster, AnthillCluster::GlobalInfrastructure) {
        return Ok(Role::Infra);
    }

    let env_file = install_dir.join(".env");
    let env = ant_library::env::env_vars_to_map(&env_file)?;
    env.get("TYPESOFANTS_ENV")
        .with_context(|| format!("no TYPESOFANTS_ENV in {}", env_file.display()))?
        .parse()
}

/// Where Prometheus scrapes the service, from its anthill.json's `ports.metrics`. On the service's
/// own port they're over mutual TLS when it serves that; on a port of their own whenever it has an
/// identity, which ant_library's Telemetry serves them to ant-monitor as. Behind ant-bouncer, on
/// its port, always over mutual TLS.
pub fn metrics_endpoint(manifest: &AnthillManifest) -> Option<MetricsEndpoint> {
    let ports = manifest.ports.as_ref()?;
    let metrics = ports.metrics.as_ref()?;
    let path = metrics.path().map(str::to_string);
    if let Some(bouncer) = manifest.bouncer_in_front_of(metrics.port()) {
        return Some(MetricsEndpoint {
            port: bouncer,
            path,
            tls: true,
        });
    }
    let tls = match ports.primary == Some(metrics.port()) {
        true => manifest.tls.as_ref().is_some_and(|tls| tls.serves()),
        false => manifest.tls.is_some(),
    };
    Some(MetricsEndpoint {
        port: metrics.port(),
        path,
        tls,
    })
}

/// Register an installed service with Consul, tagged with its role, archetype, where its metrics
/// are, for a database where its hand is, and with an identity that it serves mutual TLS. Every service
/// registers with the host's one Consul agent; the role tells global infrastructure apart.
pub async fn register(
    state: &AntHostAgentState,
    service_id: &str,
    manifest: &AnthillManifest,
    install_dir: &Path,
) -> Result<(), anyhow::Error> {
    let role = role_for(manifest, install_dir)?;
    let (port, tls) = manifest.primary_endpoint().unwrap_or((0, false));
    let archetype = manifest.archetype.as_ref().map(|a| a.name());

    state
        .sd
        .register_local_service(
            service_id,
            port,
            role,
            Registration {
                archetype,
                metrics: metrics_endpoint(manifest).as_ref(),
                hand_port: manifest.ports.as_ref().and_then(|p| p.hand),
                tls,
            },
        )
        .await
        .with_context(|| format!("register {service_id} as {role} with Consul"))
}

#[cfg(test)]
mod test {
    use std::fs;

    use ant_library::sd::{writer::MetricsEndpoint, Role};
    use anthill_manifest::AnthillManifest;
    use tempfile::TempDir;

    use super::{metrics_endpoint, role_for};

    fn installation(manifest: &str, env: &str) -> (TempDir, AnthillManifest) {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("anthill.json"), manifest).unwrap();
        fs::write(dir.path().join(".env"), env).unwrap();
        let manifest = AnthillManifest::from_file(&dir.path().join("anthill.json")).unwrap();
        (dir, manifest)
    }

    #[test]
    fn role_for_global_infrastructure_is_infra() {
        let (dir, manifest) = installation(
            r#"{ "project": "ant-measuring-the-database", "build": "makefile", "cluster": "global_infrastructure" }"#,
            "TYPESOFANTS_ENV=\"beta\"\n",
        );

        assert_eq!(role_for(&manifest, dir.path()).unwrap(), Role::Infra);
    }

    #[test]
    fn role_for_isolated_environment_is_its_typesofants_env() {
        let (dir, manifest) = installation(
            r#"{ "project": "ant-on-the-web", "build": "makefile" }"#,
            "PRIMARY_PORT=\"3231\"\nTYPESOFANTS_ENV=\"beta\"\n",
        );

        assert_eq!(role_for(&manifest, dir.path()).unwrap(), Role::Beta);
    }

    #[test]
    fn role_for_isolated_environment_without_typesofants_env_is_an_error() {
        let (dir, manifest) = installation(
            r#"{ "project": "ant-on-the-web", "build": "makefile" }"#,
            "PRIMARY_PORT=\"3231\"\n",
        );

        assert!(role_for(&manifest, dir.path()).is_err());
    }

    #[test]
    fn metrics_endpoint_is_the_declared_metrics_port() {
        let (_dir, manifest) = installation(
            r#"{ "project": "ant-on-the-web", "build": "makefile", "ports": { "primary": 3231, "metrics": 3262 } }"#,
            "",
        );

        assert_eq!(
            metrics_endpoint(&manifest),
            Some(MetricsEndpoint {
                port: 3262,
                path: None,
                tls: false
            })
        );
    }

    #[test]
    fn metrics_endpoint_keeps_a_declared_path() {
        let (_dir, manifest) = installation(
            r#"{ "project": "ant-matchmaker", "build": "makefile", "ports": { "primary": 3245, "metrics": { "port": 3245, "path": "/v1/agent/metrics" } } }"#,
            "",
        );

        assert_eq!(
            metrics_endpoint(&manifest),
            Some(MetricsEndpoint {
                port: 3245,
                path: Some("/v1/agent/metrics".to_string()),
                tls: false
            })
        );
    }

    /// Metrics on a port of their own are over mutual TLS whenever the service has an identity,
    /// even one only for its own calls; on its own port, as that port is.
    #[test]
    fn metrics_endpoint_is_over_mtls_as_its_service_serves_it() {
        for (manifest, tls) in [
            (
                r#"{ "project": "ant-who-tweets", "build": "makefile", "ports": { "metrics": 3266 }, "tls": { "callers": [] } }"#,
                true,
            ),
            (
                r#"{ "project": "ant-on-the-web", "build": "makefile", "ports": { "primary": 3231, "metrics": 3262 } }"#,
                false,
            ),
            (
                r#"{ "project": "ant-matchmaker", "build": "makefile", "ports": { "primary": 3245, "metrics": 3245 }, "tls": { "callers": ["user.*"] } }"#,
                true,
            ),
            (
                r#"{ "project": "ant-measuring-the-database", "build": "makefile", "ports": { "primary": 3244, "metrics": 3244 }, "tls": { "callers": [] } }"#,
                false,
            ),
        ] {
            let (_dir, manifest) = installation(manifest, "");

            assert_eq!(
                metrics_endpoint(&manifest).map(|m| m.tls),
                Some(tls),
                "{}",
                manifest.project
            );
        }
    }

    #[test]
    fn metrics_endpoint_is_none_without_a_metrics_port() {
        let (_dir, manifest) = installation(
            r#"{ "project": "ant-looking-pretty", "build": "makefile", "ports": { "primary": 3240 } }"#,
            "",
        );

        assert_eq!(metrics_endpoint(&manifest), None);
    }

    /// Prometheus scrapes ant-bouncer, over mutual TLS, never the program behind it.
    #[test]
    fn metrics_endpoint_is_the_bouncer_in_front_of_the_metrics_port() {
        let (_dir, manifest) = installation(
            r#"{ "project": "ant-worker-ebpf-exporter", "build": "makefile", "cluster": "global_infrastructure", "ports": { "metrics": 3278, "bouncer": { "port": 3290, "bounces": "metrics" } }, "tls": { "callers": [] } }"#,
            "",
        );

        assert_eq!(
            metrics_endpoint(&manifest),
            Some(MetricsEndpoint {
                port: 3290,
                path: None,
                tls: true
            })
        );
    }

    /// On Grafana's one port, Prometheus scrapes ant-bouncer in front of it.
    #[test]
    fn metrics_endpoint_is_the_bouncer_in_front_of_a_primary_metrics_port() {
        let (_dir, manifest) = installation(
            r#"{ "project": "ant-monitor-fe", "build": "docker", "ports": { "primary": 3243, "metrics": 3243, "bouncer": { "port": 3292, "bounces": "primary" } }, "tls": { "callers": ["service.ant-gateway"] } }"#,
            "",
        );

        assert_eq!(
            metrics_endpoint(&manifest),
            Some(MetricsEndpoint {
                port: 3292,
                path: None,
                tls: true
            })
        );
    }
}
