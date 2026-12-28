//! Each database's roles, kept as its anthill.json's tls.callers says, with each migration: one per
//! caller's identity, named after it, which the caller logs in as with its certificate
//! (projects/ant-base-db/pg_hba.conf). Each reads and writes every table, and changes no schema,
//! which only migrations do. A caller taken out of tls.callers loses its role, and its connections
//! with it. ant-zookeeper's own role is the hand's to make, so it's never a caller's.

use std::collections::BTreeSet;

use ant_library::{identity, tls};
use anyhow::Context;
use tokio_postgres::Client;
use tracing::info;

/// The roles named after an identity: every caller's, and ant-zookeeper's.
const IDENTITY_ROLES: &str = r"^(service|user|machine)\.";

/// What every caller's role may do: read and write every table, in every schema, made later too.
const CALLER_GRANTS: &str = "pg_read_all_data, pg_write_all_data, pg_monitor";

/// The role names `callers` admit in `environment`. An entry admitting names it can't list is
/// refused: a database makes each role it lets in.
pub fn caller_roles(
    callers: &[String],
    environment: &str,
) -> Result<BTreeSet<String>, anyhow::Error> {
    let zookeeper = identity::zookeeper_name();
    let mut roles = BTreeSet::new();
    for caller in callers {
        let names = tls::names(caller, environment).with_context(|| {
            format!("a database's tls.callers names each project, not {caller:?}")
        })?;
        if !names.contains(&zookeeper) {
            roles.extend(names);
        }
    }
    Ok(roles)
}

/// Makes each of `roles` the database doesn't have, and drops each named after an identity it
/// has but `roles` doesn't, but ant-zookeeper's, ending its connections first.
pub async fn keep(client: &Client, roles: &BTreeSet<String>) -> Result<(), anyhow::Error> {
    let zookeeper = identity::zookeeper_name();
    let existing: BTreeSet<String> = client
        .query(
            "select rolname::text from pg_roles where rolname ~ $1",
            &[&IDENTITY_ROLES],
        )
        .await
        .context("read the database's roles")?
        .iter()
        .map(|row| row.get(0))
        .collect();

    for role in roles {
        if !existing.contains(role) {
            info!("Making {role}'s role");
            client
                .batch_execute(&format!("create role {} login", ident(role)))
                .await
                .with_context(|| format!("make {role}"))?;
        }
        client
            .batch_execute(&format!("grant {CALLER_GRANTS} to {}", ident(role)))
            .await
            .with_context(|| format!("grant {role} its privileges"))?;
    }

    for role in existing
        .iter()
        .filter(|role| !roles.contains(*role) && **role != zookeeper)
    {
        info!("Dropping {role}'s role, no caller anymore");
        client
            .execute(
                "select pg_terminate_backend(pid) from pg_stat_activity where usename = $1",
                &[role],
            )
            .await
            .with_context(|| format!("end {role}'s connections"))?;
        client
            .batch_execute(&format!("drop role {}", ident(role)))
            .await
            .with_context(|| format!("drop {role}"))?;
    }
    Ok(())
}

/// `name` as an SQL identifier.
fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::caller_roles;

    fn callers(entries: &[&str]) -> Vec<String> {
        entries.iter().map(|e| e.to_string()).collect()
    }

    #[test]
    fn caller_roles_are_each_callers_in_the_environment_and_as_infra() {
        let roles = caller_roles(
            &callers(&["service.ant-on-the-web", "service.ant-measuring-the-database"]),
            "beta",
        )
        .unwrap();

        assert_eq!(
            roles.into_iter().collect::<Vec<_>>(),
            vec![
                "service.ant-measuring-the-database.beta",
                "service.ant-measuring-the-database.infra",
                "service.ant-on-the-web.beta",
                "service.ant-on-the-web.infra",
            ]
        );
    }

    /// ant-zookeeper's role is the hand's, a member of the owner: never a caller's.
    #[test]
    fn caller_roles_leave_out_ant_zookeeper() {
        let roles = caller_roles(&callers(&["service.ant-zookeeper"]), "prod").unwrap();

        assert!(roles.is_empty());
    }

    #[test]
    fn caller_roles_refuse_an_entry_admitting_many() {
        assert!(caller_roles(&callers(&["service.ant-archive.*"]), "prod").is_err());
    }
}
