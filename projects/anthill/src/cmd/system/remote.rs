//! The fleet's hosts `ah system` commands run on, and the sudo password they run as root with, over
//! ant-zookeeper's SSH runner.

use std::path::Path;

use ant_library::services::{host_id, Services};
use anyhow::Context;

pub(crate) use ant_zookeeper::remote::run_as_root;

/// The hosts named, each as 008, antworker008 or antworker008.hosts.typesofants.org, in order and
/// once each. Without any, every host ant-host-agent deploys to.
pub(crate) fn hosts(root: &Path, named: &[String]) -> Result<Vec<String>, anyhow::Error> {
    let mut hosts: Vec<String> = match named.is_empty() {
        true => fleet(
            &Services::from_path(&root.join("services.json")).context("reading services.json")?,
        ),
        false => named.iter().map(|host| host_id(host)).collect(),
    };
    hosts.sort();
    hosts.dedup();
    Ok(hosts)
}

/// Every host ant-host-agent deploys to.
pub(crate) fn fleet(services: &Services) -> Vec<String> {
    services.hosts().map(|(id, _)| id.to_string()).collect()
}

/// The ant user's sudo password, asked once: it's the same on every host.
pub(crate) fn sudo_password() -> Result<String, anyhow::Error> {
    rpassword::prompt_password("sudo password for ant: ").context("reading the sudo password")
}

#[cfg(test)]
mod test {
    use ant_library::services::Services;
    use serde_json::json;

    use super::fleet;

    #[test]
    fn fleet_is_every_active_deployable_host_in_order() {
        let services: Services = serde_json::from_value(json!({
            "hosts": {
                "antworker002": { "auto_deployable": true, "architecture": "aarch64", "services": [] },
                "antworker001": { "auto_deployable": true, "architecture": "aarch64", "services": [] },
                "antworker000": {
                    "inactive": true, "auto_deployable": true, "architecture": "aarch64", "services": []
                },
                "greg01": { "auto_deployable": false, "architecture": "x86_64", "services": [] }
            }
        }))
        .unwrap();

        assert_eq!(fleet(&services), vec!["antworker001", "antworker002"]);
    }
}
