//! Who a certificate says its holder is, as ant-notary (SPIRE) issues it, ant-host-agent writes its
//! files, and every server and client checks it. docs/design/2026-12-13-mtls.md, Identities.

/// ant-notary's trust domain, every SPIFFE ID's host.
pub const TRUST_DOMAIN: &str = "typesofants.org";

/// The project whose identity is its host's, `machine.<host>`: the host's ant-host-agent.
pub const MACHINE_SERVICE_ID: &str = "ant-host-agent";

/// The host's spire-agent, which ships the spiffe-helper each identity unit runs.
pub const NOTARY_AGENT_SERVICE_ID: &str = "ant-notary-agent";

/// Where the host's spire-agent serves the Workload API, as ant-notary-agent's agent.conf.ctmpl
/// says.
pub const AGENT_SOCKET: &str = "/run/spire/agent.sock";

/// A host's identity, ant-host-agent's there.
pub fn machine_name(host: &str) -> String {
    format!("machine.{host}")
}

/// The project that deploys every service and migrates every database, from the laptop.
pub const ZOOKEEPER_SERVICE_ID: &str = "ant-zookeeper";

/// ant-zookeeper's identity, serving every environment: each ant-host-agent admits it, and each
/// database lets it in as the database's owner.
pub fn zookeeper_name() -> String {
    service_name(ZOOKEEPER_SERVICE_ID, "infra")
}

/// The project whose Prometheus scrapes every role's services.
pub const MONITOR_SERVICE_ID: &str = "ant-monitor";

/// ant-monitor's identity, global infrastructure: every service's metrics port admits it, and
/// nothing else.
pub fn monitor_name() -> String {
    service_name(MONITOR_SERVICE_ID, "infra")
}

/// A person's identity, their laptop's.
pub fn user_name(user: &str) -> String {
    format!("user.{user}")
}

/// A project's identity in a role, Consul's `Meta.role`: prod, beta, dev or infra.
pub fn service_name(project: &str, role: &str) -> String {
    format!("service.{project}.{role}")
}

/// The name `project`'s instance on `host` in `role` serves as: the host's for its ant-host-agent,
/// the project's in its role for every other.
pub fn server_name(project: &str, host: &str, role: &str) -> String {
    match project {
        MACHINE_SERVICE_ID => machine_name(host),
        _ => service_name(project, role),
    }
}

/// The SPIFFE ID of a dotted name: `machine.antworker004` is
/// `spiffe://typesofants.org/machine/antworker004`. Its labels have no dots of their own.
pub fn spiffe_id(name: &str) -> String {
    format!("spiffe://{TRUST_DOMAIN}/{}", name.replace('.', "/"))
}

/// The unit ant-host-agent writes beside a service's, running spiffe-helper and the ant-identity
/// it runs, which keep the service's certificate files current. ant-notary issues the service's identity only to it.
pub fn identity_unit(service_id: &str) -> String {
    format!("{service_id}-identity.service")
}

/// The files of an identity, in its `tls/` directory.
pub const CERTIFICATE_FILE: &str = "cert.pem";
pub const KEY_FILE: &str = "key.pem";
pub const ROOTS_FILE: &str = "roots.pem";

/// The environment variable naming a service's `tls/` directory, as TYPESOFANTS_SECRET_DIR names
/// its secrets'.
pub const TLS_DIR_VAR: &str = "TYPESOFANTS_TLS_DIR";

#[cfg(test)]
mod test {
    use super::{identity_unit, machine_name, server_name, service_name, spiffe_id, user_name};

    #[test]
    fn server_name_is_the_hosts_for_its_agent() {
        assert_eq!(
            server_name("ant-host-agent", "antworker004", "infra"),
            "machine.antworker004"
        );
        assert_eq!(
            server_name("ant-printing-press", "antworker004", "prod"),
            "service.ant-printing-press.prod"
        );
    }

    #[test]
    fn spiffe_ids_are_the_names_labels_as_a_path() {
        assert_eq!(
            spiffe_id(&machine_name("antworker004")),
            "spiffe://typesofants.org/machine/antworker004"
        );
        assert_eq!(
            spiffe_id(&service_name("ant-zookeeper", "infra")),
            "spiffe://typesofants.org/service/ant-zookeeper/infra"
        );
        assert_eq!(
            spiffe_id(&user_name("kaspar")),
            "spiffe://typesofants.org/user/kaspar"
        );
    }

    #[test]
    fn identity_units_are_named_after_their_service() {
        assert_eq!(
            identity_unit("ant-host-agent"),
            "ant-host-agent-identity.service"
        );
    }
}
