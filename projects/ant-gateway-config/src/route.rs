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
    /// Pages nginx keeps and answers itself, none when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<RouteCache>,
    /// The upstreams serve mutual TLS: nginx proxies to them as ant-gateway, requiring their
    /// certificates to name `service.<project>.<role>`.
    #[serde(default)]
    pub tls: bool,
    /// The upstreams' role when it isn't `env`: infra for global infrastructure, which serves
    /// every environment, while its routes are its environment's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// The certificates an internal route lets through, by name: the project's tls.callers in its
    /// environment. None lets any source on the LAN through, as before routes had callers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub callers: Vec<String>,
}

/// Pages the same for every visitor without `cookie`, which nginx keeps for `seconds` and answers
/// itself: a burst of visitors costs the upstream one render. A request with the cookie is the
/// visitor's own, never kept nor answered from what's kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteCache {
    /// Exact paths, e.g. "/".
    pub paths: Vec<String>,
    pub cookie: String,
    pub seconds: u32,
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

/// A cookie nginx can read as a variable, $cookie_<name>.
fn valid_cookie(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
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
        if !valid_name(&self.project)
            || !valid_name(&self.env)
            || self.role.as_deref().is_some_and(|role| !valid_name(role))
        {
            anyhow::bail!("project, env and role must be [a-z0-9-]");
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
        if let Some(name) = self.callers.iter().find(|name| !valid_host(name)) {
            anyhow::bail!("invalid caller [{name}], must be [A-Za-z0-9.-]");
        }
        anyhow::ensure!(
            self.callers.is_empty() || self.visibility == Visibility::Internal,
            "only an internal route lets callers through, browsers on the internet have no \
             certificate"
        );
        if let Some(cache) = &self.cache {
            if !valid_cookie(&cache.cookie) {
                anyhow::bail!(
                    "invalid cache cookie [{}], must be [A-Za-z0-9_]",
                    cache.cookie
                );
            }
            if cache.paths.is_empty() {
                anyhow::bail!("a cache needs at least one path");
            }
            if let Some(path) = cache.paths.iter().find(|p| !valid_path(p)) {
                anyhow::bail!("invalid cache path [{path}]");
            }
            if let Some(path) = cache.paths.iter().find(|p| self.prefix_of(p).is_none()) {
                anyhow::bail!("cache path [{path}] isn't under the route's paths");
            }
            if !(1..=3600).contains(&cache.seconds) {
                anyhow::bail!("cache seconds must be 1 to 3600, not {}", cache.seconds);
            }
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

    /// The longest of this route's path prefixes `path` is under, nginx's choice among them.
    fn prefix_of(&self, path: &str) -> Option<usize> {
        self.effective_paths()
            .into_iter()
            .filter(|prefix| path.starts_with(prefix))
            .map(str::len)
            .max()
    }

    /// Whether this route caches a page `other` serves: nginx answers an exact path first, so it
    /// would take the page from `other`'s longer prefix.
    fn caches_page_of(&self, other: &Route) -> bool {
        self.cache
            .iter()
            .flat_map(|c| &c.paths)
            .any(|path| other.prefix_of(path) > self.prefix_of(path))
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
            || self.caches_page_of(other)
            || other.caches_page_of(self)
    }

    /// The nginx upstream block's name, unique per project and environment.
    pub fn upstream_name(&self) -> String {
        format!("{}_{}", self.project, self.env).replace('-', "_")
    }
}

#[cfg(test)]
mod test {
    use super::{Route, RouteCache, Upstream, Visibility};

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
            cache: None,
            tls: false,
            role: None,
            callers: vec![],
        }
    }

    fn cached(cache: RouteCache) -> Route {
        Route {
            cache: Some(cache),
            ..route("ant-looking-pretty", "typesofants.org", &[])
        }
    }

    fn home() -> RouteCache {
        RouteCache {
            paths: vec!["/".to_string()],
            cookie: "typesofants_auth".to_string(),
            seconds: 10,
        }
    }

    /// A route keeps only its own pages: one of typesofants.org/api's can't be ant-looking-pretty's.
    #[test]
    fn route_caching_outside_its_paths_is_invalid() {
        let web = Route {
            cache: Some(home()),
            ..route("ant-on-the-web", "typesofants.org", &["/api"])
        };

        assert!(web.validate().is_err());
    }

    /// nginx answers an exact path before any prefix, so a page under another route's longer
    /// prefix would be taken from it.
    #[test]
    fn route_caching_another_routes_page_conflicts() {
        let pretty = cached(RouteCache {
            paths: vec!["/api/ants".to_string()],
            ..home()
        });
        let web = route("ant-on-the-web", "typesofants.org", &["/api"]);

        assert!(pretty.conflicts_with(&web));
        assert!(web.conflicts_with(&pretty));
    }

    #[test]
    fn route_with_cache_is_valid() {
        cached(home()).validate().unwrap();
    }

    /// The cache's cookie and paths end up in nginx's config too, and a page kept for longer than
    /// an hour isn't one anyone means to.
    #[test]
    fn route_with_bad_cache_is_invalid() {
        for bad in [
            RouteCache {
                cookie: "auth; return 200".to_string(),
                ..home()
            },
            RouteCache {
                cookie: String::new(),
                ..home()
            },
            RouteCache {
                paths: vec!["/ {".to_string()],
                ..home()
            },
            RouteCache {
                paths: vec![],
                ..home()
            },
            RouteCache {
                seconds: 0,
                ..home()
            },
            RouteCache {
                seconds: 3601,
                ..home()
            },
        ] {
            assert!(cached(bad.clone()).validate().is_err(), "accepted {bad:?}");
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
            Route {
                role: Some("infra; return 200".to_string()),
                ..route("ant-on-the-web", "typesofants.org", &[])
            },
        ] {
            assert!(bad.validate().is_err(), "accepted {bad:?}");
        }
    }

    /// A caller's name goes into nginx's config, in a regex.
    #[test]
    fn route_with_a_caller_breaking_out_is_invalid() {
        let route = Route {
            visibility: Visibility::Internal,
            callers: vec!["user.kasparpoland(,|$)\" 1; default 1; #".to_string()],
            ..route("ant-monitor", "ant-monitor.typesofants.org", &[])
        };

        assert!(route.validate().is_err());
    }

    #[test]
    fn route_letting_callers_through_publicly_is_invalid() {
        let route = Route {
            callers: vec!["user.kasparpoland".to_string()],
            ..route("ant-on-the-web", "typesofants.org", &[])
        };

        assert!(route.validate().is_err());
    }

    #[test]
    fn internal_route_with_callers_is_valid() {
        Route {
            visibility: Visibility::Internal,
            callers: vec![
                "user.kasparpoland".to_string(),
                "service.ant-monitor-fe.prod".to_string(),
            ],
            tls: true,
            ..route("ant-monitor", "ant-monitor.typesofants.org", &[])
        }
        .validate()
        .unwrap();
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
