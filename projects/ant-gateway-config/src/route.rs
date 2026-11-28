use serde::{Deserialize, Serialize};

/// Who may reach a route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    /// Anyone on the internet.
    Public,
    /// Only the LAN. Its domain's DNS record points at the gateway's LAN address, and nginx also
    /// refuses other sources, since the public port 443 is the same listener.
    Internal,
}

/// A host:port serving a route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Upstream {
    pub host: String,
    pub port: u16,
}

/// What ant-zookeeper sends: where a project's environment is reachable. How nginx finds the
/// upstreams is this service's business, the shape stays the same.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    pub project: String,
    pub env: String,
    pub domain: String,
    /// Path prefixes on `domain`, none means all of it.
    #[serde(default)]
    pub paths: Vec<String>,
    pub visibility: Visibility,
    pub upstreams: Vec<Upstream>,
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn valid_host(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

fn valid_path(s: &str) -> bool {
    s.starts_with('/')
        && !s.contains("..")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-~".contains(c))
}

impl Route {
    /// Every field is written into nginx's config, so only characters that can't end or open a
    /// directive are allowed.
    pub fn validate(&self) -> Result<(), anyhow::Error> {
        if !valid_name(&self.project) || !valid_name(&self.env) {
            anyhow::bail!("project and env must be [a-z0-9-]");
        }
        if !valid_host(&self.domain) || self.domain.chars().any(|c| c.is_ascii_uppercase()) {
            anyhow::bail!("invalid domain [{}]", self.domain);
        }
        if let Some(path) = self.paths.iter().find(|p| !valid_path(p)) {
            anyhow::bail!("invalid path [{path}], must start with / and be [A-Za-z0-9/._-~]");
        }
        if self.upstreams.is_empty() {
            anyhow::bail!("a route needs at least one upstream");
        }
        if let Some(u) = self
            .upstreams
            .iter()
            .find(|u| !valid_host(&u.host) || u.port == 0)
        {
            anyhow::bail!("invalid upstream [{}:{}]", u.host, u.port);
        }
        Ok(())
    }

    /// The path prefixes this route claims, "/" when it has none.
    pub fn effective_paths(&self) -> Vec<&str> {
        if self.paths.is_empty() {
            vec!["/"]
        } else {
            self.paths.iter().map(String::as_str).collect()
        }
    }

    /// Whether this is the same route, which an update replaces.
    pub fn same_key(&self, other: &Route) -> bool {
        self.project == other.project && self.env == other.env && self.domain == other.domain
    }

    /// Whether `other`, a different route, claims a path of this route's domain.
    pub fn conflicts_with(&self, other: &Route) -> bool {
        if self.same_key(other) || self.domain != other.domain {
            return false;
        }
        let theirs = other.effective_paths();
        self.effective_paths().iter().any(|p| theirs.contains(p))
    }

    /// The nginx upstream block's name, unique per project and environment.
    pub fn upstream_name(&self) -> String {
        format!("{}_{}", self.project, self.env).replace('-', "_")
    }
}

#[cfg(test)]
mod test {
    use super::{Route, Upstream, Visibility};

    pub fn route(project: &str, domain: &str, paths: &[&str]) -> Route {
        Route {
            project: project.to_string(),
            env: "prod".to_string(),
            domain: domain.to_string(),
            paths: paths.iter().map(|p| p.to_string()).collect(),
            visibility: Visibility::Public,
            upstreams: vec![Upstream {
                host: "antworker001.hosts.typesofants.org".to_string(),
                port: 3231,
            }],
        }
    }

    #[test]
    fn route_is_valid() {
        route("ant-on-the-web", "typesofants.org", &["/api"])
            .validate()
            .unwrap();
    }

    /// Every field ends up in nginx's config, nothing may break out of its directive.
    #[test]
    fn route_with_nginx_syntax_is_invalid() {
        for bad in [
            route("ant-on-the-web", "typesofants.org", &["/api; return 200"]),
            route("ant-on-the-web", "typesofants.org", &["/api {"]),
            route("ant-on-the-web", "typesofants.org", &["api"]),
            route("ant-on-the-web", "typesofants.org;", &[]),
            route("ant on the web", "typesofants.org", &[]),
            Route {
                upstreams: vec![Upstream {
                    host: "x; deny all".to_string(),
                    port: 1,
                }],
                ..route("ant-on-the-web", "typesofants.org", &[])
            },
        ] {
            assert!(bad.validate().is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn route_without_upstreams_is_invalid() {
        let route = Route {
            upstreams: vec![],
            ..route("ant-on-the-web", "typesofants.org", &[])
        };

        assert!(route.validate().is_err());
    }

    #[test]
    fn routes_claiming_the_same_path_of_a_domain_conflict() {
        let web = route("ant-on-the-web", "typesofants.org", &["/api"]);
        let other = route("ant-other", "typesofants.org", &["/api", "/x"]);

        assert!(web.conflicts_with(&other));
    }

    /// No paths means the whole domain, "/".
    #[test]
    fn routes_without_paths_claim_the_root() {
        let web = route("ant-on-the-web", "typesofants.org", &[]);
        let pretty = route("ant-looking-pretty", "typesofants.org", &["/"]);

        assert!(web.conflicts_with(&pretty));
    }

    #[test]
    fn routes_of_different_paths_or_domains_do_not_conflict() {
        let web = route("ant-on-the-web", "typesofants.org", &["/api"]);

        assert!(!web.conflicts_with(&route("ant-looking-pretty", "typesofants.org", &["/"])));
        assert!(!web.conflicts_with(&route(
            "ant-monitor",
            "ant-monitor.typesofants.org",
            &["/api"]
        )));
    }

    /// Updating a route replaces it, it can't conflict with its old self.
    #[test]
    fn route_does_not_conflict_with_itself() {
        let web = route("ant-on-the-web", "typesofants.org", &["/api"]);

        assert!(!web.conflicts_with(&web.clone()));
    }
}
