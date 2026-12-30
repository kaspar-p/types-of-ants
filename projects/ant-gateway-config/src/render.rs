//! Generates nginx's config from the stored routes. With "approach A", upstreams are the host:port
//! lists ant-zookeeper sends. Resolving them from Consul instead would change only this module.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use crate::route::{Route, RouteCache, Visibility};

/// What the generated config needs from the gateway it runs in.
#[derive(Debug, Clone)]
pub struct RenderConfig {
    pub certificate: String,
    pub certificate_key: String,
    /// The sources an internal route accepts, e.g. 192.168.1.0/24.
    pub lan_cidrs: Vec<String>,
    /// Where nginx keeps cached routes' pages, writable by its workers.
    pub cache_dir: String,
    /// ant-gateway's identity's files as its container sees them: what it presents to upstreams
    /// serving mutual TLS, and the roots it checks their certificates and callers' with.
    pub identity_dir: String,
}

impl RenderConfig {
    fn identity_file(&self, file: &str) -> String {
        format!("{}/{file}", self.identity_dir)
    }
}

/// How deep a chain from our roots goes: the certificate, ant-notary's intermediate and the root.
const VERIFY_DEPTH: u32 = 3;

/// 1 when the request's certificate is one `route` lets through, else 0.
fn caller_variable(route: &Route) -> String {
    format!("$ant_caller_{}", route.upstream_name())
}

/// The cache every cached route's pages are kept in.
const CACHE_ZONE: &str = "ant_routes";

/// Whether a request skips the cache of routes keyed by `cookie`: 1 skips, 0 may use it.
fn skip_variable(cookie: &str) -> String {
    format!("$ant_cache_skip_{cookie}")
}

/// A location's directives sending its requests to `route`'s upstream.
fn proxy(conf: &mut String, route: &Route, config: &RenderConfig) {
    if route.visibility == Visibility::Internal {
        for cidr in &config.lan_cidrs {
            writeln!(conf, "        allow {cidr};").unwrap();
        }
        writeln!(conf, "        deny all;").unwrap();
    }
    if !route.callers.is_empty() {
        writeln!(conf, "        if ({} = 0) {{", caller_variable(route)).unwrap();
        writeln!(conf, "            return 403;").unwrap();
        writeln!(conf, "        }}").unwrap();
    }
    match route.tls {
        true => {
            writeln!(conf, "        proxy_pass https://{};", route.upstream_name()).unwrap();
            for (directive, file) in [
                ("proxy_ssl_certificate", "cert.pem"),
                ("proxy_ssl_certificate_key", "key.pem"),
                ("proxy_ssl_trusted_certificate", "roots.pem"),
            ] {
                writeln!(conf, "        {directive} {};", config.identity_file(file)).unwrap();
            }
            writeln!(conf, "        proxy_ssl_verify on;").unwrap();
            writeln!(conf, "        proxy_ssl_verify_depth {VERIFY_DEPTH};").unwrap();
            writeln!(
                conf,
                "        proxy_ssl_name service.{}.{};",
                route.project,
                route.role.as_deref().unwrap_or(&route.env)
            )
            .unwrap();
            writeln!(conf, "        proxy_ssl_server_name on;").unwrap();
        }
        false => writeln!(conf, "        proxy_pass http://{};", route.upstream_name()).unwrap(),
    }
    // Upstream keepalive and WebSocket upgrades both need HTTP/1.1.
    writeln!(conf, "        proxy_http_version 1.1;").unwrap();
    writeln!(conf, "        proxy_set_header Upgrade $http_upgrade;").unwrap();
    writeln!(
        conf,
        "        proxy_set_header Connection $ant_route_connection;"
    )
    .unwrap();
    writeln!(conf, "        proxy_set_header Host $host;").unwrap();
    writeln!(conf, "        proxy_set_header X-Real-IP $remote_addr;").unwrap();
    writeln!(
        conf,
        "        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;"
    )
    .unwrap();
    writeln!(conf, "        proxy_set_header X-Forwarded-Proto $scheme;").unwrap();
    writeln!(conf, "        proxy_redirect off;").unwrap();
}

/// nginx's config for `routes`: one upstream per project and environment, one server per domain,
/// one location per path. Sorted, so the same routes always give the same text.
pub fn render(routes: &[Route], config: &RenderConfig) -> String {
    let mut upstreams: BTreeMap<String, &Route> = BTreeMap::new();
    let mut domains: BTreeMap<&str, BTreeMap<&str, &Route>> = BTreeMap::new();
    for route in routes {
        upstreams.insert(route.upstream_name(), route);
        for path in route.effective_paths() {
            domains
                .entry(route.domain.as_str())
                .or_default()
                .insert(path, route);
        }
    }

    let mut cached: BTreeMap<&str, BTreeMap<&str, (&Route, &RouteCache)>> = BTreeMap::new();
    let mut cookies: BTreeSet<&str> = BTreeSet::new();
    for route in routes {
        if let Some(cache) = &route.cache {
            cookies.insert(cache.cookie.as_str());
            for path in &cache.paths {
                cached
                    .entry(route.domain.as_str())
                    .or_default()
                    .insert(path, (route, cache));
            }
        }
    }

    let mut conf = String::from("# Generated by ant-gateway-config, edits are overwritten.\n");

    if !cookies.is_empty() {
        writeln!(
            conf,
            "\nproxy_cache_path {} keys_zone={CACHE_ZONE}:10m max_size=256m inactive=10m;",
            config.cache_dir
        )
        .unwrap();
    }
    // A request is skipped, neither kept nor answered from the cache, when it has the cookie or
    // is Next.js's own fetch (RSC), which refreshes a page after a change.
    for cookie in &cookies {
        writeln!(
            conf,
            "\nmap \"$cookie_{cookie}$http_rsc\" {} {{",
            skip_variable(cookie)
        )
        .unwrap();
        writeln!(conf, "    default 1;").unwrap();
        writeln!(conf, "    \"\" 0;").unwrap();
        writeln!(conf, "}}").unwrap();
    }

    // A WebSocket upgrade passes Connection: upgrade on, anything else an empty Connection, which
    // keeps the request on a pooled connection to the upstream.
    writeln!(conf, "\nmap $http_upgrade $ant_route_connection {{").unwrap();
    writeln!(conf, "    default upgrade;").unwrap();
    writeln!(conf, "    '' '';").unwrap();
    writeln!(conf, "}}").unwrap();

    // Each route's callers by their certificates' names: verified, and a CN among them.
    for (_, route) in upstreams.iter().filter(|(_, r)| !r.callers.is_empty()) {
        writeln!(
            conf,
            "\nmap \"$ssl_client_verify:$ssl_client_s_dn\" {} {{",
            caller_variable(route)
        )
        .unwrap();
        writeln!(conf, "    default 0;").unwrap();
        for name in &route.callers {
            let name = name.replace('.', "\\.");
            writeln!(conf, "    \"~^SUCCESS:(.*,)?CN={name}(,|$)\" 1;").unwrap();
        }
        writeln!(conf, "}}").unwrap();
    }

    for (name, route) in &upstreams {
        let mut servers: Vec<String> = route
            .upstreams
            .iter()
            .map(|u| format!("{}:{}", u.host, u.port))
            .collect();
        servers.sort();
        writeln!(conf, "\nupstream {name} {{").unwrap();
        for server in servers {
            writeln!(conf, "    server {server} max_fails=3 fail_timeout=10s;").unwrap();
        }
        // nginx closes an idle upstream connection first, so it never reuses one the upstream
        // closed: every upstream keeps them longer (ant-looking-pretty's KEEP_ALIVE_TIMEOUT).
        writeln!(conf, "    keepalive 16;\n    keepalive_timeout 60s;\n}}").unwrap();
    }

    for (domain, locations) in &domains {
        writeln!(conf, "\nserver {{").unwrap();
        writeln!(conf, "    listen 443 ssl;").unwrap();
        writeln!(conf, "    listen [::]:443 ssl;").unwrap();
        writeln!(conf, "    http2 on;").unwrap();
        writeln!(conf, "    server_name {domain};").unwrap();
        writeln!(conf, "    ssl_certificate {};", config.certificate).unwrap();
        writeln!(conf, "    ssl_certificate_key {};", config.certificate_key).unwrap();
        // Plain HTTP sent to this port goes on to HTTPS, not to nginx's 400.
        writeln!(conf, "    error_page 497 =308 https://$host$request_uri;").unwrap();
        // A browser is asked for its certificate only on a domain with callers to check.
        if locations.values().any(|route| !route.callers.is_empty()) {
            writeln!(
                conf,
                "    ssl_client_certificate {};",
                config.identity_file("roots.pem")
            )
            .unwrap();
            writeln!(conf, "    ssl_verify_client optional;").unwrap();
            writeln!(conf, "    ssl_verify_depth {VERIFY_DEPTH};").unwrap();
        }
        for (path, route) in locations {
            writeln!(conf, "\n    location {path} {{").unwrap();
            proxy(&mut conf, route, config);
            writeln!(conf, "    }}").unwrap();
        }
        for (path, (route, cache)) in cached.get(domain).into_iter().flatten() {
            let skip = skip_variable(&cache.cookie);
            writeln!(conf, "\n    location = {path} {{").unwrap();
            proxy(&mut conf, route, config);
            writeln!(conf, "        proxy_cache {CACHE_ZONE};").unwrap();
            writeln!(conf, "        proxy_cache_valid 200 {}s;", cache.seconds).unwrap();
            writeln!(conf, "        proxy_cache_lock on;").unwrap();
            // Not on errors: a broken upstream shows, to visitors and site.down's probe alike.
            writeln!(conf, "        proxy_cache_use_stale updating;").unwrap();
            writeln!(conf, "        proxy_cache_background_update on;").unwrap();
            writeln!(conf, "        proxy_ignore_headers Cache-Control Expires;").unwrap();
            writeln!(conf, "        proxy_cache_bypass {skip};").unwrap();
            writeln!(
                conf,
                "        proxy_no_cache {skip} $upstream_http_set_cookie;"
            )
            .unwrap();
            writeln!(conf, "    }}").unwrap();
        }
        writeln!(conf, "}}").unwrap();
    }

    conf
}

#[cfg(test)]
mod test {
    use super::{render, RenderConfig};
    use crate::route::{Route, RouteCache, Upstream, Visibility};

    fn config() -> RenderConfig {
        RenderConfig {
            certificate: "/run/secrets/tls_cert".to_string(),
            certificate_key: "/run/secrets/tls_key".to_string(),
            lan_cidrs: vec!["192.168.1.0/24".to_string()],
            cache_dir: "/var/cache/nginx/ant-routes".to_string(),
            identity_dir: "/run/typesofants/tls".to_string(),
        }
    }

    fn route(project: &str, env: &str, domain: &str, paths: &[&str]) -> Route {
        Route {
            project: project.to_string(),
            env: env.to_string(),
            domain: domain.to_string(),
            paths: paths.iter().map(|p| p.to_string()).collect(),
            visibility: Visibility::Public,
            upstreams: vec![
                Upstream {
                    host: "antworker001.hosts.typesofants.org".to_string(),
                    port: 3231,
                },
                Upstream {
                    host: "antworker003.hosts.typesofants.org".to_string(),
                    port: 3231,
                },
            ],
            cache: None,
            tls: false,
            role: None,
            callers: vec![],
        }
    }

    /// ant-archive-fe, letting only the person and Grafana through ant-gateway, and serving mutual
    /// TLS to it.
    fn internal() -> Route {
        Route {
            visibility: Visibility::Internal,
            tls: true,
            callers: vec![
                "user.kasparpoland".to_string(),
                "service.ant-monitor-fe.prod".to_string(),
            ],
            ..route(
                "ant-archive-fe",
                "prod",
                "ant-archive-fe.typesofants.org",
                &[],
            )
        }
    }

    /// The main site, its home page kept for visitors who aren't logged in.
    fn site(domain: &str) -> Route {
        Route {
            cache: Some(RouteCache {
                paths: vec!["/".to_string()],
                cookie: "typesofants_auth".to_string(),
                seconds: 10,
            }),
            ..route("ant-looking-pretty", "prod", domain, &[])
        }
    }

    /// The text of the block that starts with `header`, up to its closing brace.
    fn block<'a>(conf: &'a str, header: &str) -> &'a str {
        let start = conf
            .find(header)
            .unwrap_or_else(|| panic!("no [{header}] in:\n{conf}"));
        let mut depth = 0;
        for (i, c) in conf[start..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return &conf[start..start + i + 1];
                    }
                }
                _ => {}
            }
        }
        panic!("unclosed [{header}]")
    }

    #[test]
    fn render_proxies_each_path_to_the_routes_upstreams() {
        let conf = render(
            &[route(
                "ant-on-the-web",
                "prod",
                "typesofants.org",
                &["/api"],
            )],
            &config(),
        );

        let upstream = block(&conf, "upstream ant_on_the_web_prod {");
        assert!(upstream.contains("server antworker001.hosts.typesofants.org:3231"));
        assert!(upstream.contains("server antworker003.hosts.typesofants.org:3231"));

        let server = block(&conf, "server {");
        assert!(server.contains("listen 443 ssl;"));
        assert!(server.contains("server_name typesofants.org;"));
        assert!(server.contains("ssl_certificate /run/secrets/tls_cert;"));
        assert!(server.contains("ssl_certificate_key /run/secrets/tls_key;"));
        let location = block(server, "location /api {");
        assert!(location.contains("proxy_pass http://ant_on_the_web_prod;"));
        assert!(!location.contains("deny all;"));
    }

    #[test]
    fn render_lets_only_the_lan_reach_internal_routes() {
        let monitor = Route {
            visibility: Visibility::Internal,
            ..route("ant-monitor", "prod", "ant-monitor.typesofants.org", &[])
        };

        let conf = render(&[monitor], &config());

        let location = block(&conf, "location / {");
        let allow = location.find("allow 192.168.1.0/24;").expect("no allow");
        let deny = location.find("deny all;").expect("no deny");
        assert!(allow < deny, "the allow must come first:\n{location}");
    }

    /// Projects sharing a domain, like typesofants.org's / and /api, are one server block.
    #[test]
    fn render_puts_routes_of_one_domain_in_one_server() {
        let conf = render(
            &[
                route("ant-on-the-web", "prod", "typesofants.org", &["/api"]),
                route("ant-looking-pretty", "prod", "typesofants.org", &[]),
            ],
            &config(),
        );

        assert_eq!(conf.matches("server_name typesofants.org;").count(), 1);
        let server = block(&conf, "server {");
        assert!(block(server, "location /api {").contains("proxy_pass http://ant_on_the_web_prod;"));
        assert!(
            block(server, "location / {").contains("proxy_pass http://ant_looking_pretty_prod;")
        );
    }

    /// The same set of routes always renders the same file, so nothing reloads for no reason.
    #[test]
    fn render_does_not_depend_on_route_order() {
        let a = route("ant-on-the-web", "prod", "typesofants.org", &["/api"]);
        let b = route("ant-monitor", "prod", "ant-monitor.typesofants.org", &[]);

        assert_eq!(
            render(&[a.clone(), b.clone()], &config()),
            render(&[b, a], &config())
        );
    }

    /// ant-gateway's own site is the default server. A generated server taking that over would
    /// answer every unknown host, as when www.typesofants.org got ant-monitor's 403.
    #[test]
    fn render_never_claims_the_default_server() {
        let conf = render(
            &[route(
                "ant-monitor",
                "prod",
                "ant-monitor.typesofants.org",
                &[],
            )],
            &config(),
        );

        assert!(!conf.contains("default_server"));
    }

    /// WebSockets (Grafana Live, for one) upgrade through every route, other requests keep their
    /// pooled connections to the upstream.
    #[test]
    fn render_passes_websocket_upgrades_through() {
        let conf = render(
            &[route(
                "ant-monitor-fe",
                "prod",
                "ant-monitor-fe.typesofants.org",
                &[],
            )],
            &config(),
        );

        let map = block(&conf, "map $http_upgrade $ant_route_connection {");
        assert!(map.contains("default upgrade;"));
        assert!(map.contains("'' '';"));
        let location = block(&conf, "location / {");
        assert!(location.contains("proxy_set_header Upgrade $http_upgrade;"));
        assert!(location.contains("proxy_set_header Connection $ant_route_connection;"));
        assert!(location.contains("proxy_http_version 1.1;"));
    }

    /// The upstream sees the client like the main site's hand-written config showed it:
    /// ant-on-the-web throttles by X-Real-IP and X-Forwarded-For, and its redirects pass unchanged.
    #[test]
    fn render_passes_the_client_through() {
        let conf = render(
            &[route(
                "ant-on-the-web",
                "prod",
                "typesofants.org",
                &["/api"],
            )],
            &config(),
        );

        let location = block(&conf, "location /api {");
        assert!(location.contains("proxy_set_header X-Real-IP $remote_addr;"));
        assert!(location.contains("proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;"));
        assert!(location.contains("proxy_redirect off;"));
    }

    #[test]
    fn render_serves_http2() {
        let conf = render(
            &[route(
                "ant-on-the-web",
                "prod",
                "typesofants.org",
                &["/api"],
            )],
            &config(),
        );

        assert!(block(&conf, "server {").contains("http2 on;"));
    }

    /// Plain HTTP sent to the TLS port, like http://www.typesofants.org:443, is chosen a server by
    /// its Host, so a route's server sends it on to HTTPS like ant-gateway's own default server does.
    #[test]
    fn render_sends_plain_http_on_the_tls_port_to_https() {
        let conf = render(
            &[route(
                "ant-on-the-web",
                "prod",
                "typesofants.org",
                &["/api"],
            )],
            &config(),
        );

        assert!(block(&conf, "server {").contains("error_page 497 =308 https://$host$request_uri;"));
    }

    /// The map is defined once, a second definition of a variable stops nginx from loading.
    #[test]
    fn render_defines_the_upgrade_map_once() {
        let conf = render(
            &[
                route("ant-monitor", "prod", "ant-monitor.typesofants.org", &[]),
                route(
                    "ant-monitor-fe",
                    "prod",
                    "ant-monitor-fe.typesofants.org",
                    &[],
                ),
            ],
            &config(),
        );

        assert_eq!(
            conf.matches("map $http_upgrade $ant_route_connection")
                .count(),
            1
        );
    }

    /// A burst of anonymous visitors, like the scanner that took the site down, is answered from
    /// what nginx kept, the upstream renders the page once every few seconds.
    #[test]
    fn render_keeps_a_routes_pages_for_visitors_without_its_cookie() {
        let conf = render(&[site("typesofants.org")], &config());

        assert!(conf.contains(
            "proxy_cache_path /var/cache/nginx/ant-routes keys_zone=ant_routes:10m max_size=256m inactive=10m;"
        ));
        let location = block(&conf, "location = / {");
        assert!(location.contains("proxy_pass http://ant_looking_pretty_prod;"));
        assert!(location.contains("proxy_cache ant_routes;"));
        assert!(location.contains("proxy_cache_valid 200 10s;"));
        // One visitor renders it while the others wait, then get it.
        assert!(location.contains("proxy_cache_lock on;"));
        assert!(location.contains("proxy_cache_use_stale updating;"));
        // Next.js says its pages are private, they're kept regardless; the cookie decides.
        assert!(location.contains("proxy_ignore_headers Cache-Control Expires;"));
        // The client still sees everything, like the uncached location.
        assert!(location.contains("proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;"));
        // The rest of the site isn't kept.
        assert!(!block(&conf, "location / {").contains("proxy_cache"));
    }

    /// A logged-in visitor's page has their favorites: it's never kept, and never answered with
    /// someone else's. Next.js's own fetches, with an RSC header, refresh the page after a change.
    #[test]
    fn render_never_keeps_nor_serves_a_visitors_own_page() {
        let conf = render(&[site("typesofants.org")], &config());

        let map = block(
            &conf,
            "map \"$cookie_typesofants_auth$http_rsc\" $ant_cache_skip_typesofants_auth {",
        );
        assert!(map.contains("default 1;"));
        assert!(map.contains("\"\" 0;"));
        let location = block(&conf, "location = / {");
        assert!(location.contains("proxy_cache_bypass $ant_cache_skip_typesofants_auth;"));
        assert!(location.contains(
            "proxy_no_cache $ant_cache_skip_typesofants_auth $upstream_http_set_cookie;"
        ));
    }

    /// typesofants.org and www share the cookie, and a second definition of the map or the cache's
    /// zone stops nginx from loading.
    #[test]
    fn render_defines_a_cookies_map_and_the_cache_once() {
        let conf = render(
            &[site("typesofants.org"), site("www.typesofants.org")],
            &config(),
        );

        assert_eq!(
            conf.matches("$ant_cache_skip_typesofants_auth {").count(),
            1
        );
        assert_eq!(conf.matches("proxy_cache_path").count(), 1);
        assert_eq!(conf.matches("location = / {").count(), 2);
    }

    /// Without a cached route nginx needs no cache directory.
    #[test]
    fn render_without_cached_routes_has_no_cache() {
        let conf = render(
            &[route(
                "ant-on-the-web",
                "prod",
                "typesofants.org",
                &["/api"],
            )],
            &config(),
        );

        assert!(!conf.contains("proxy_cache"));
    }

    /// ant-gateway is the upstream's caller, by its certificate, and requires the upstream's to
    /// name the project in its environment: a LAN device answering on its port can't stand in.
    #[test]
    fn render_proxies_over_mutual_tls_to_an_upstream_serving_it() {
        let conf = render(&[internal()], &config());

        let location = block(&conf, "location / {");
        assert!(location.contains("proxy_pass https://ant_archive_fe_prod;"));
        assert!(location.contains("proxy_ssl_certificate /run/typesofants/tls/cert.pem;"));
        assert!(location.contains("proxy_ssl_certificate_key /run/typesofants/tls/key.pem;"));
        assert!(location.contains("proxy_ssl_trusted_certificate /run/typesofants/tls/roots.pem;"));
        assert!(location.contains("proxy_ssl_verify on;"));
        assert!(location.contains("proxy_ssl_name service.ant-archive-fe.prod;"));
        assert!(location.contains("proxy_ssl_server_name on;"));
    }

    /// ant-monitor is global infrastructure: its route is prod's, its certificate infra's.
    #[test]
    fn render_requires_the_name_of_an_upstream_in_its_own_role() {
        let conf = render(
            &[Route {
                role: Some("infra".to_string()),
                ..internal()
            }],
            &config(),
        );

        let location = block(&conf, "location / {");
        assert!(location.contains("proxy_pass https://ant_archive_fe_prod;"));
        assert!(location.contains("proxy_ssl_name service.ant-archive-fe.infra;"));
    }

    #[test]
    fn render_proxies_plain_http_to_an_upstream_without_tls() {
        let conf = render(
            &[route("ant-on-the-web", "prod", "typesofants.org", &["/api"])],
            &config(),
        );

        assert!(!conf.contains("proxy_ssl"));
    }

    /// The route asks for a certificate from our roots, and lets through only its callers'.
    #[test]
    fn render_lets_only_an_internal_routes_callers_through() {
        let conf = render(&[internal()], &config());

        let server = block(&conf, "server {");
        assert!(server.contains("ssl_client_certificate /run/typesofants/tls/roots.pem;"));
        assert!(server.contains("ssl_verify_client optional;"));
        let map = block(
            &conf,
            "map \"$ssl_client_verify:$ssl_client_s_dn\" $ant_caller_ant_archive_fe_prod {",
        );
        assert!(map.contains("default 0;"));
        assert!(map.contains("\"~^SUCCESS:(.*,)?CN=user\\.kasparpoland(,|$)\" 1;"));
        assert!(
            map.contains("\"~^SUCCESS:(.*,)?CN=service\\.ant-monitor-fe\\.prod(,|$)\" 1;")
        );
        let location = block(server, "location / {");
        assert!(location.contains("if ($ant_caller_ant_archive_fe_prod = 0) {"));
        assert!(location.contains("return 403;"));
        // Still only from the LAN.
        assert!(location.contains("deny all;"));
    }

    /// An internal route without callers lets the LAN through, as before.
    #[test]
    fn render_asks_no_certificate_of_an_internal_route_without_callers() {
        let monitor = Route {
            visibility: Visibility::Internal,
            ..route("ant-monitor", "prod", "ant-monitor.typesofants.org", &[])
        };

        let conf = render(&[monitor], &config());

        assert!(!conf.contains("ssl_verify_client"));
        assert!(!conf.contains("$ant_caller_"));
    }
}
