use std::{fmt::Display, str::FromStr};

pub mod pg;
pub mod reader;
pub mod writer;

/// Which part of the fleet a registered service belongs to, stored as `Meta.role` in Consul.
///
/// Applications belong to their environment (`TYPESOFANTS_ENV`), so prod services find prod
/// services and beta finds beta. Infra services (`"cluster": "global_infrastructure"` in
/// anthill.json) run on every host for every environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Prod,
    Beta,
    Dev,
    Infra,
}

impl Role {
    /// This process's role: the environment it was deployed for, from `TYPESOFANTS_ENV`.
    pub fn from_env() -> Result<Self, anyhow::Error> {
        dotenv::var("TYPESOFANTS_ENV")
            .map_err(|e| anyhow::anyhow!("no TYPESOFANTS_ENV: {e}"))?
            .parse()
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Prod => "prod",
            Role::Beta => "beta",
            Role::Dev => "dev",
            Role::Infra => "infra",
        }
    }
}

impl Display for Role {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Role {
    type Err = anyhow::Error;

    /// Accepts the values of `TYPESOFANTS_ENV`, and "infra".
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "prod" => Ok(Role::Prod),
            "beta" => Ok(Role::Beta),
            "dev" => Ok(Role::Dev),
            "infra" => Ok(Role::Infra),
            other => Err(anyhow::anyhow!("unknown role [{other}]")),
        }
    }
}
