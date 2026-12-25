use std::{collections::HashSet, sync::Arc};

use axum::{routing::MethodRouter, Router};
use http::Method;

/// Builder that registers axum routes and tracks their descriptions for a
/// generated fallback handler. Call [`Routes::build`] to get the finished
/// [`Router`] with a `fallback` already attached.
///
/// Sub-routers expose `pub fn routes() -> Routes<S>` without calling `build`.
/// Only the top-level assembly (lib.rs / main.rs / test fixtures) calls `build`.
///
/// ```rust,ignore
/// let router = Routes::new()
///     .merge_routes(version::routes())
///     .nest_routes("/ants", ants::routes())
///     .get("/ping", get(api_ping))
///     .build()
///     .with_state(state);
/// ```
pub struct Routes<S = ()> {
    router: Router<S>,
    descriptions: Vec<(Method, String)>,
    paths: HashSet<&'static str>,
}

impl<S> Default for Routes<S>
where
    S: Clone + Send + Sync + 'static,
{
    fn default() -> Self {
        Self::new()
    }
}

impl<S> Routes<S>
where
    S: Clone + Send + Sync + 'static,
{
    pub fn new() -> Self {
        Self {
            router: Router::new(),
            descriptions: Vec::new(),
            paths: HashSet::new(),
        }
    }

    /// Merge a `Routes` builder into this one. Descriptions are carried over
    /// unchanged.
    pub fn merge_routes(mut self, other: Routes<S>) -> Self {
        self.router = self.router.merge(other.router);
        self.descriptions.extend(other.descriptions);
        self.paths.extend(other.paths);
        self
    }

    /// Nest a `Routes` builder under `path`. Each carried-over description has
    /// its path prefixed with `path`.
    pub fn nest_routes(mut self, path: &'static str, inner: Routes<S>) -> Self {
        self.router = self.router.nest(path, inner.router);
        for (method, route) in inner.descriptions {
            self.descriptions.push((method, format!("{path}{route}")));
        }
        self
    }

    pub fn get(mut self, path: &'static str, method_router: MethodRouter<S>) -> Self {
        self.descriptions.push((Method::GET, path.to_string()));
        self.register(path, method_router)
    }

    pub fn post(mut self, path: &'static str, method_router: MethodRouter<S>) -> Self {
        self.descriptions.push((Method::POST, path.to_string()));
        self.register(path, method_router)
    }

    pub fn put(mut self, path: &'static str, method_router: MethodRouter<S>) -> Self {
        self.descriptions.push((Method::PUT, path.to_string()));
        self.register(path, method_router)
    }

    pub fn head(mut self, path: &'static str, method_router: MethodRouter<S>) -> Self {
        self.descriptions.push((Method::HEAD, path.to_string()));
        self.register(path, method_router)
    }

    pub fn delete(mut self, path: &'static str, method_router: MethodRouter<S>) -> Self {
        self.descriptions.push((Method::DELETE, path.to_string()));
        self.register(path, method_router)
    }

    /// Apply a [`tower::Layer`] to all routes in this builder.
    pub fn layer<L>(self, layer: L) -> Self
    where
        L: tower::Layer<axum::routing::Route> + Clone + Send + Sync + 'static,
        L::Service: tower::Service<axum::extract::Request, Error = std::convert::Infallible>
            + Clone
            + Send
            + Sync
            + 'static,
        <L::Service as tower::Service<axum::extract::Request>>::Response:
            axum::response::IntoResponse + 'static,
        <L::Service as tower::Service<axum::extract::Request>>::Future: Send + 'static,
    {
        Self {
            router: self.router.layer(layer),
            descriptions: self.descriptions,
            paths: self.paths,
        }
    }

    /// Consume the builder, attach a generated fallback, and return the
    /// finished [`Router`].
    pub fn build(self) -> Router<S> {
        let mut lines: Vec<String> = self
            .descriptions
            .iter()
            .map(|(method, path)| format!("{method} {path}"))
            .collect();
        lines.sort();
        let descriptions = Arc::new(lines);
        self.router.fallback(move || {
            let d = descriptions.clone();
            async move {
                let strs: Vec<&str> = d.iter().map(|s| s.as_str()).collect();
                crate::api_fallback(&strs)
            }
        })
    }

    // Uses route_with_tsr for the first registration of a path; plain route()
    // for subsequent registrations on the same path to avoid TSR conflicts.
    // Catch-all routes (e.g. `/{*path}`) are registered without TSR: the
    // redirect path `/{*path}/` would put a segment after the wildcard, which
    // axum rejects. Neither is a path ending in a slash, which is the twin of
    // the one without, nor a path whose twin is already a route, like `/{key}`
    // after `/{namespace}/`: each is a route of its own, never a redirect to
    // the other, so the one ending in a slash is registered first.
    fn register(mut self, path: &'static str, method_router: MethodRouter<S>) -> Self {
        let is_catch_all = path.contains("{*");
        let is_twin = path.ends_with('/')
            || self.paths.iter().any(|p| {
                *p != path && shape(p).trim_end_matches('/') == shape(path).trim_end_matches('/')
            });
        if is_catch_all || is_twin || self.paths.contains(path) {
            self.router = self.router.route(path, method_router);
        } else {
            use axum_extra::routing::RouterExt;
            self.router = self.router.route_with_tsr(path, method_router);
        }
        self.paths.insert(path);
        self
    }
}

/// `path` with its parameters' names left out: `/{a}/` and `/{b}/` are the same route to axum.
fn shape(path: &str) -> String {
    let mut shape = String::new();
    let mut in_param = false;
    for c in path.chars() {
        match c {
            '{' => {
                in_param = true;
                shape.push_str("{}");
            }
            '}' => in_param = false,
            c if !in_param => shape.push(c),
            _ => {}
        }
    }
    shape
}

#[cfg(test)]
mod test {
    use axum::{body::Body, routing::get};
    use http::{Request, StatusCode};
    use tower::ServiceExt;

    use super::Routes;

    async fn status(router: axum::Router, uri: &str) -> StatusCode {
        router
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn a_route_redirects_its_trailing_slash() {
        let router = Routes::new().get("/{key}", get(|| async { "key" })).build();

        assert_eq!(status(router, "/k/").await, StatusCode::PERMANENT_REDIRECT);
    }

    /// The route with the slash is a route of its own, never a redirect to the one without it.
    #[tokio::test]
    async fn a_route_and_its_trailing_slash_twin_are_two_routes() {
        let router = Routes::new()
            .get("/{namespace}/", get(|| async { StatusCode::ACCEPTED }))
            .get("/{key}", get(|| async { StatusCode::OK }))
            .build();

        assert_eq!(status(router.clone(), "/k").await, StatusCode::OK);
        assert_eq!(status(router, "/k/").await, StatusCode::ACCEPTED);
    }
}
