use std::path::Path;

use ant_library::sd::Role;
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

/// Register an installed service with Consul, tagged with its role and archetype.
pub async fn register(
    state: &AntHostAgentState,
    service_id: &str,
    manifest: &AnthillManifest,
    install_dir: &Path,
) -> Result<(), anyhow::Error> {
    let role = role_for(manifest, install_dir)?;
    let port = manifest.ports.as_ref().and_then(|p| p.primary).unwrap_or(0);
    let archetype = manifest.archetype.as_ref().map(|a| a.name());

    let sd = match manifest.cluster {
        AnthillCluster::GlobalInfrastructure => &state.infra_sd,
        AnthillCluster::IsolatedEnvironment => &state.sd,
    };

    sd.register_local_service(service_id, port, role, archetype)
        .await
        .with_context(|| format!("register {service_id} as {role} with Consul"))
}

#[cfg(test)]
mod test {
    use std::fs;

    use ant_library::sd::Role;
    use anthill_manifest::AnthillManifest;
    use tempfile::TempDir;

    use super::role_for;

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
            "PORT=\"3231\"\nTYPESOFANTS_ENV=\"beta\"\n",
        );

        assert_eq!(role_for(&manifest, dir.path()).unwrap(), Role::Beta);
    }

    #[test]
    fn role_for_isolated_environment_without_typesofants_env_is_an_error() {
        let (dir, manifest) = installation(
            r#"{ "project": "ant-on-the-web", "build": "makefile" }"#,
            "PORT=\"3231\"\n",
        );

        assert!(role_for(&manifest, dir.path()).is_err());
    }
}
