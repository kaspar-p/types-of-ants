//! Prometheus metrics for every long-running service. A service declares its metrics as a typed
//! struct with `metrics!`, keeps it in its state, and records with plain calls:
//!
//! ```rust,ignore
//! state.metrics.ants_suggested.inc();
//! ```
//!
//! `Telemetry` registers them next to the metrics every service gets (HTTP requests by route,
//! start time, build) and serves all of it at `/metrics` on `METRICS_PORT`.

use std::{
    panic::AssertUnwindSafe,
    pin::Pin,
    sync::{Arc, RwLock},
    task::{Context as TaskContext, Poll},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use axum::{
    body::{Body, Bytes},
    extract::{MatchedPath, Request, State},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use futures_util::FutureExt;
use http::{header::CONTENT_TYPE, HeaderValue, StatusCode};
use http_body::{Frame, SizeHint};
use prometheus_client::{
    collector::Collector,
    encoding::{
        text::{encode_eof, encode_registry},
        DescriptorEncoder, EncodeLabelSet, EncodeMetric,
    },
    metrics::{
        counter::ConstCounter, gauge::ConstGauge, histogram::exponential_buckets, MetricType,
    },
};
use tracing::info;

pub use prometheus_client::{
    metrics::{counter::Counter, family::Family, gauge::Gauge, histogram::Histogram},
    registry::Registry,
};

/// Declare a service's metrics as a struct of typed fields. Each field is registered under its
/// name, prefixed with the service's, and its doc comment is the metric's help text. A field is
/// made with `Default`, or with the expression after `=`:
///
/// ```rust,ignore
/// ant_library::metrics! {
///     pub struct Metrics {
///         /// Ants suggested by users.
///         ants_suggested: Counter,
///         /// Seconds an import took.
///         import_seconds: Histogram = Histogram::new([0.1, 1.0, 10.0]),
///     }
/// }
/// ```
#[macro_export]
macro_rules! metrics {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $(
                $(#[doc = $doc:literal])*
                $field:ident : $ty:ty $(= $init:expr)?
            ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Debug)]
        $vis struct $name {
            $( pub $field: $ty, )*
        }

        impl $name {
            /// Register every metric, named after its field, with its doc comment as help.
            pub fn register(registry: &mut $crate::metrics::Registry) -> Self {
                $(
                    let $field: $ty = $crate::__metric_init!($($init)?);
                    registry.register(
                        stringify!($field),
                        concat!($($doc),*).trim(),
                        $field.clone(),
                    );
                )*
                Self { $( $field, )* }
            }
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __metric_init {
    () => {
        Default::default()
    };
    ($init:expr) => {
        $init
    };
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct RequestLabels {
    method: String,
    route: String,
    status: u16,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct RouteLabels {
    method: String,
    route: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct BuildLabels {
    version: String,
}

/// Every service's HTTP metrics, named the same everywhere so one query covers all of them.
#[derive(Clone)]
struct HttpMetrics {
    requests: Family<RequestLabels, Counter>,
    duration: Family<RequestLabels, Histogram, fn() -> Histogram>,
    in_flight: Family<RouteLabels, Gauge>,
    response_size: Family<RequestLabels, Histogram, fn() -> Histogram>,
}

fn response_size_buckets() -> Histogram {
    // 64 bytes to 1GiB, archive blobs are large.
    Histogram::new(exponential_buckets(64.0, 4.0, 13))
}

/// A response body that records how many bytes went out, once it's finished or dropped, so
/// streamed bodies and responses cut short count too.
struct SizedBody {
    inner: Body,
    bytes: u64,
    size: Histogram,
}

impl http_body::Body for SizedBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let polled = Pin::new(&mut self.inner).poll_frame(cx);
        if let Poll::Ready(Some(Ok(frame))) = &polled {
            if let Some(data) = frame.data_ref() {
                self.bytes += data.len() as u64;
            }
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for SizedBody {
    fn drop(&mut self) {
        self.size.observe(self.bytes as f64);
    }
}

/// Counts a request as in flight until it's dropped, also when the client gives up early.
struct InFlight(Gauge);

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.dec();
    }
}

/// A histogram of seconds from `from` to at least `to`, each bucket sqrt(2) above the last. A
/// quantile interpolates within one bucket, so it's off by at most that: doubling buckets made a
/// 680ms page read as 0.88s.
pub fn seconds_histogram(from: f64, to: f64) -> Histogram {
    let length = ((to / from).log2() * 2.0).ceil() as u16 + 1;
    Histogram::new(exponential_buckets(from, std::f64::consts::SQRT_2, length))
}

fn request_buckets() -> Histogram {
    seconds_histogram(0.005, 10.0)
}

/// A service's metrics, served at `/metrics`. Every metric is named after the service, so the
/// same names from two services never mix: ant-on-the-web's are ant_on_the_web_*.
pub struct Telemetry {
    /// Its refusals on the metrics port count for it.
    service: String,
    registry: Arc<RwLock<Registry>>,
    /// Metrics named the same in every service, `ant_*`, each labeled with what it's about, like
    /// `ant_tls_handshake_failures_total{service}`: the service's prefix would make them one
    /// name per service.
    shared: Arc<RwLock<Registry>>,
    http: HttpMetrics,
}

impl Telemetry {
    /// A registry for `service` (like "ant-on-the-web"), with the metrics every service has.
    pub fn new(service: &str) -> Self {
        let mut registry = Registry::with_prefix(service.replace('-', "_"));

        let http = HttpMetrics {
            requests: Family::default(),
            duration: Family::new_with_constructor(request_buckets),
            in_flight: Family::default(),
            response_size: Family::new_with_constructor(response_size_buckets),
        };
        registry.register(
            "http_requests",
            "HTTP requests, by method, matched route and status.",
            http.requests.clone(),
        );
        registry.register(
            "http_request_duration_seconds",
            "Seconds to answer an HTTP request, by method, matched route and status.",
            http.duration.clone(),
        );
        registry.register(
            "http_requests_in_flight",
            "HTTP requests being answered right now, by method and matched route.",
            http.in_flight.clone(),
        );
        registry.register(
            "http_response_size_bytes",
            "Bytes sent per HTTP response, by method, matched route and status.",
            http.response_size.clone(),
        );

        let start_time: Gauge<f64, std::sync::atomic::AtomicU64> = Gauge::default();
        start_time.set(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or_default(),
        );
        registry.register(
            "process_start_time_seconds",
            "When the process started, as a Unix timestamp.",
            start_time,
        );

        let build: Family<BuildLabels, Gauge> = Family::default();
        build
            .get_or_create(&BuildLabels {
                version: std::env::var("VERSION").unwrap_or_else(|_| "unknown".to_string()),
            })
            .set(1);
        registry.register("build_info", "The running build.", build);

        let mut shared = Registry::with_prefix("ant");
        let tls = crate::tls::metrics();
        shared.register(
            "tls_handshake_failures",
            "TLS handshakes refused, by the serving service and why.",
            tls.handshake_failures.clone(),
        );
        shared.register(
            "tls_denied",
            "Callers whose handshake passed but whom tls.callers doesn't name, by service.",
            tls.denied.clone(),
        );

        Self {
            service: service.to_string(),
            registry: Arc::new(RwLock::new(registry)),
            shared: Arc::new(RwLock::new(shared)),
            http,
        }
    }

    /// Register metrics named the same in every service, under `ant_`.
    pub fn register_shared<M>(&mut self, register: impl FnOnce(&mut Registry) -> M) -> M {
        let mut shared = self.shared.write().expect("metrics registry poisoned");
        register(&mut shared)
    }

    /// Register a service's `metrics!` struct, named under the service: `Metrics::register`.
    pub fn register<M>(&mut self, register: impl FnOnce(&mut Registry) -> M) -> M {
        let mut registry = self.registry.write().expect("metrics registry poisoned");
        register(&mut registry)
    }

    /// Serve a database pool's checkouts and connections, read from it on every scrape. The DAOs
    /// take a connection for each query, so checkouts per request are queries per request.
    pub fn register_pool(&mut self, pool: Arc<crate::db::ConnectionPool>) {
        let mut registry = self.registry.write().expect("metrics registry poisoned");
        registry.register_collector(Box::new(PoolCollector(pool)));
    }

    /// Count and time every request `router` answers, by its matched route.
    pub fn instrument<S: Clone + Send + Sync + 'static>(&self, router: Router<S>) -> Router<S> {
        router.route_layer(middleware::from_fn_with_state(
            self.http.clone(),
            record_request,
        ))
    }

    /// `GET /metrics`, everything registered in the Prometheus text format.
    pub fn metrics_router(&self) -> Router {
        Router::new()
            .route("/metrics", get(render))
            .with_state((self.registry.clone(), self.shared.clone()))
    }

    /// Serve `/metrics` on `METRICS_PORT`, its own listener, as the service's identity: gateway
    /// routes only ever point at a service's primary port, so metrics are never public.
    pub async fn serve(self) -> Result<tokio::task::JoinHandle<()>, anyhow::Error> {
        self.serve_as(crate::tls::Files::from_env()).await
    }

    /// [`Telemetry::serve`] as `identity`, for ant-host-agent, whose identity is its host's.
    pub async fn serve_as(
        self,
        identity: Option<crate::tls::Files>,
    ) -> Result<tokio::task::JoinHandle<()>, anyhow::Error> {
        let port: u16 = std::env::var("METRICS_PORT")
            .context("no METRICS_PORT, declare ports.metrics in the project's anthill.json")?
            .parse()
            .context("METRICS_PORT was not u16")?;
        let listener = crate::serve::listener(port)
            .await
            .with_context(|| format!("metrics on {port}"))?;
        info!("Serving metrics on {port}");
        Ok(self.serve_on(listener, identity))
    }

    /// Serve `/metrics` from `listener`: with an identity, mutual TLS to ant-monitor's alone,
    /// whichever role the service is, and plain HTTP without one, as in `ah dev`.
    pub fn serve_on(
        self,
        listener: tokio::net::TcpListener,
        identity: Option<crate::tls::Files>,
    ) -> tokio::task::JoinHandle<()> {
        let mtls = identity.map(|files| crate::tls::Mtls::new(&self.service, files, scrapers()));
        let router = self.metrics_router();
        tokio::spawn(async move {
            if let Err(e) = crate::serve::serve_another(listener, router, mtls).await {
                tracing::error!("ANT-ERR-162: Metrics server stopped: {e:#}");
            }
        })
    }
}

/// Who may read a metrics port: ant-monitor's Prometheus alone, whichever role the service is.
/// ant-bouncer admits the same in front of a program that can't serve TLS.
pub fn scrapers() -> crate::tls::Callers {
    crate::tls::Callers::new(
        vec![format!("service.{}", crate::identity::MONITOR_SERVICE_ID)],
        crate::sd::Role::Infra.as_str(),
    )
}

struct PoolCollector(Arc<crate::db::ConnectionPool>);

impl std::fmt::Debug for PoolCollector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PoolCollector")
    }
}

impl Collector for PoolCollector {
    fn encode(&self, mut encoder: DescriptorEncoder) -> Result<(), std::fmt::Error> {
        let state = self.0.state();
        let stats = &state.statistics;

        let mut checkouts = encoder.encode_descriptor(
            "db_pool_checkouts",
            "Connections taken from the database pool: one was free, it had to wait for one, or none came in time.",
            None,
            MetricType::Counter,
        )?;
        for (wait, count) in [
            ("immediate", stats.get_direct),
            ("waited", stats.get_waited),
            ("timed_out", stats.get_timed_out),
        ] {
            ConstCounter::new(count).encode(checkouts.encode_family(&[("wait", wait)])?)?;
        }

        ConstCounter::new(stats.get_wait_time.as_secs_f64()).encode(encoder.encode_descriptor(
            "db_pool_checkout_wait_seconds",
            "Seconds spent waiting for a connection from the database pool, all checkouts together.",
            None,
            MetricType::Counter,
        )?)?;

        let mut connections = encoder.encode_descriptor(
            "db_pool_connections",
            "Connections the database pool holds, idle or in use by a query.",
            None,
            MetricType::Gauge,
        )?;
        for (connection_state, count) in [
            ("idle", state.idle_connections),
            ("in_use", state.connections - state.idle_connections),
        ] {
            ConstGauge::new(i64::from(count))
                .encode(connections.encode_family(&[("state", connection_state)])?)?;
        }

        ConstGauge::new(i64::from(self.0.config().max_size)).encode(encoder.encode_descriptor(
            "db_pool_max_connections",
            "Connections the database pool may hold at once: in use at this many, a checkout waits.",
            None,
            MetricType::Gauge,
        )?)?;

        ConstCounter::new(stats.connections_created).encode(encoder.encode_descriptor(
            "db_pool_connections_opened",
            "Connections the database pool opened to the database.",
            None,
            MetricType::Counter,
        )?)?;

        self.0.held_seconds().encode(encoder.encode_descriptor(
            "db_pool_held_seconds",
            "Seconds each checkout held its database connection. A DAO checks out once a query, so it's a query's time as the service sees it: network, database and both hosts' CPUs.",
            None,
            MetricType::Histogram,
        )?)?;

        Ok(())
    }
}

async fn record_request(State(http): State<HttpMetrics>, req: Request, next: Next) -> Response {
    let method = req.method().to_string();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "unmatched".to_string());
    let in_flight = http
        .in_flight
        .get_or_create(&RouteLabels {
            method: method.clone(),
            route: route.clone(),
        })
        .clone();
    in_flight.inc();
    let _in_flight = InFlight(in_flight);
    let start = Instant::now();

    let record = |status: StatusCode| {
        let labels = RequestLabels {
            method,
            route,
            status: status.as_u16(),
        };
        let seconds = start.elapsed().as_secs_f64();
        http.requests.get_or_create(&labels).inc();
        http.duration.get_or_create(&labels).observe(seconds);
        (labels, seconds)
    };

    // A panic becomes a 500 in the service's CatchPanicLayer, outside this layer, so it's
    // counted here and passed on for that layer to answer.
    let response = match AssertUnwindSafe(next.run(req)).catch_unwind().await {
        Ok(response) => response,
        Err(panic) => {
            record(StatusCode::INTERNAL_SERVER_ERROR);
            std::panic::resume_unwind(panic)
        }
    };
    let (labels, seconds) = record(response.status());

    let size = http.response_size.get_or_create(&labels).clone();
    let (mut parts, body) = response.into_parts();
    // The caller times the whole call, so it can tell this service's part from the network's,
    // the kernels' and its own.
    if let Ok(timing) = HeaderValue::from_str(&format!("handler;dur={:.3}", seconds * 1000.0)) {
        parts.headers.insert("server-timing", timing);
    }
    Response::from_parts(
        parts,
        Body::new(SizedBody {
            inner: body,
            bytes: 0,
            size,
        }),
    )
}

type Registries = (Arc<RwLock<Registry>>, Arc<RwLock<Registry>>);

async fn render(State((registry, shared)): State<Registries>) -> Response {
    let mut text = String::new();
    let encoded = {
        let registry = registry.read().expect("metrics registry poisoned");
        let shared = shared.read().expect("metrics registry poisoned");
        encode_registry(&mut text, &registry)
            .and_then(|()| encode_registry(&mut text, &shared))
            .and_then(|()| encode_eof(&mut text))
    };
    match encoded {
        Ok(()) => (
            [(
                CONTENT_TYPE,
                "application/openmetrics-text; version=1.0.0; charset=utf-8",
            )],
            text,
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, crate::errors::chain(&e)).into_response(),
    }
}

#[cfg(test)]
mod test {
    use axum::{body::Body, routing::get, Router};
    use http::{Request, StatusCode};
    use prometheus_client::encoding::EncodeLabelSet;
    use tower::ServiceExt;

    use super::{Counter, Family, Gauge, Histogram, Telemetry};

    #[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
    struct EmailLabels {
        provider: String,
    }

    crate::metrics! {
        struct TestMetrics {
            /// Ants suggested by users.
            ants_suggested: Counter,
            /// When the last tweet went out, as a Unix timestamp.
            last_tweet: Gauge,
            /// Emails sent, by provider.
            emails_sent: Family<EmailLabels, Counter>,
            /// Seconds an import took.
            import_seconds: Histogram = Histogram::new([0.1, 1.0, 10.0]),
        }
    }

    async fn scrape(telemetry: &Telemetry) -> String {
        let res = telemetry
            .metrics_router()
            .oneshot(Request::get("/metrics").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        String::from_utf8(body.to_vec()).unwrap()
    }

    /// Fields are typed, readable in tests, and named after the service, with their doc comment
    /// as the help text.
    #[tokio::test]
    async fn metrics_are_served_under_the_service_name() {
        let mut telemetry = Telemetry::new("ant-on-the-web");
        let metrics = telemetry.register(TestMetrics::register);

        metrics.ants_suggested.inc();
        metrics.last_tweet.set(1_700_000_000);
        metrics
            .emails_sent
            .get_or_create(&EmailLabels {
                provider: "mailjet".to_string(),
            })
            .inc();
        metrics.import_seconds.observe(0.5);

        assert_eq!(metrics.ants_suggested.get(), 1);
        let text = scrape(&telemetry).await;
        assert!(text.contains("# HELP ant_on_the_web_ants_suggested Ants suggested by users."));
        assert!(text.contains("ant_on_the_web_ants_suggested_total 1"));
        assert!(text.contains("ant_on_the_web_last_tweet 1700000000"));
        assert!(text.contains("ant_on_the_web_emails_sent_total{provider=\"mailjet\"} 1"));
        assert!(text.contains("ant_on_the_web_import_seconds_bucket{le=\"1.0\"} 1"));
    }

    /// Requests are counted by the matched route, never the raw path, so ids don't each make a
    /// series.
    #[tokio::test]
    async fn http_requests_are_counted_by_route() {
        let telemetry = Telemetry::new("ant-on-the-web");
        let app = telemetry.instrument(Router::new().route("/ants/{id}", get(|| async { "ant" })));

        for id in ["1", "2"] {
            let res = app
                .clone()
                .oneshot(
                    Request::get(format!("/ants/{id}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
        }

        let text = scrape(&telemetry).await;
        assert!(
            text.contains(
                "ant_on_the_web_http_requests_total{method=\"GET\",route=\"/ants/{id}\",status=\"200\"} 2"
            ),
            "{text}"
        );
        assert!(text.contains(
            "ant_on_the_web_http_request_duration_seconds_count{method=\"GET\",route=\"/ants/{id}\",status=\"200\"} 2"
        ));
        assert!(!text.contains("/ants/1"));
    }

    /// A panicking handler answers 500 through the service's CatchPanicLayer, which wraps the
    /// router, so the request must count as a 500 or a success rate would miss every crash.
    #[tokio::test]
    async fn http_requests_that_panic_are_counted_as_500() {
        async fn backup() -> &'static str {
            panic!("ant-archive unreachable")
        }
        let telemetry = Telemetry::new("ant-backing-it-up");
        let app = telemetry
            .instrument(Router::new().route("/backup", get(backup)))
            .layer(tower_http::catch_panic::CatchPanicLayer::custom(
                crate::middleware::catch_panic,
            ));

        let res = app
            .oneshot(Request::get("/backup").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let text = scrape(&telemetry).await;
        assert!(
            text.contains("ant_backing_it_up_http_requests_total{method=\"GET\",route=\"/backup\",status=\"500\"} 1"),
            "{text}"
        );
        assert!(text.contains(
            "ant_backing_it_up_http_request_duration_seconds_count{method=\"GET\",route=\"/backup\",status=\"500\"} 1"
        ));
        assert!(text.contains(
            "ant_backing_it_up_http_requests_in_flight{method=\"GET\",route=\"/backup\"} 0"
        ));
    }

    #[tokio::test]
    async fn metrics_include_the_build() {
        let telemetry = Telemetry::new("ant-on-the-web");

        let text = scrape(&telemetry).await;

        assert!(text.contains("ant_on_the_web_process_start_time_seconds "));
        assert!(text.contains("ant_on_the_web_build_info{"));
    }

    /// A service recording metrics must declare where they're served. No test sets METRICS_PORT.
    #[tokio::test]
    async fn serve_without_metrics_port_is_an_error() {
        let telemetry = Telemetry::new("ant-on-the-web");

        assert!(telemetry.serve().await.is_err());
    }

    /// Requests being answered right now, by route: 1 while the handler runs, 0 after.
    #[tokio::test]
    async fn http_requests_in_flight_are_counted() {
        use std::sync::Arc;
        use tokio::sync::Notify;

        let telemetry = Telemetry::new("ant-on-the-web");
        let release = Arc::new(Notify::new());
        let entered = Arc::new(Notify::new());
        let app = {
            let (release, entered) = (release.clone(), entered.clone());
            telemetry.instrument(Router::new().route(
                "/slow",
                get(move || async move {
                    entered.notify_one();
                    release.notified().await;
                    "done"
                }),
            ))
        };

        let request = tokio::spawn(app.oneshot(Request::get("/slow").body(Body::empty()).unwrap()));
        entered.notified().await;
        let during = scrape(&telemetry).await;
        release.notify_one();
        request.await.unwrap().unwrap();
        let after = scrape(&telemetry).await;

        let in_flight = "ant_on_the_web_http_requests_in_flight{method=\"GET\",route=\"/slow\"}";
        assert!(during.contains(&format!("{in_flight} 1")), "{during}");
        assert!(after.contains(&format!("{in_flight} 0")), "{after}");
    }

    /// Bytes sent per response, by route, counted as the body goes out: streamed bodies without
    /// a Content-Length count too.
    #[tokio::test]
    async fn http_response_sizes_are_recorded_by_route() {
        let telemetry = Telemetry::new("ant-on-the-web");
        let app = telemetry.instrument(
            Router::new()
                .route("/hello", get(|| async { "hello world" }))
                .route(
                    "/stream",
                    get(|| async {
                        let chunks = futures_util::stream::iter(["ab", "cde"].map(|c| {
                            Ok::<_, std::convert::Infallible>(axum::body::Bytes::from(c))
                        }));
                        Body::from_stream(chunks)
                    }),
                ),
        );

        for path in ["/hello", "/stream"] {
            let res = app
                .clone()
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap();
        }

        let text = scrape(&telemetry).await;
        assert!(
            text.contains(
                "ant_on_the_web_http_response_size_bytes_sum{method=\"GET\",route=\"/hello\",status=\"200\"} 11.0"
            ),
            "{text}"
        );
        assert!(text.contains(
            "ant_on_the_web_http_response_size_bytes_sum{method=\"GET\",route=\"/stream\",status=\"200\"} 5.0"
        ));
        assert!(text.contains(
            "ant_on_the_web_http_response_size_bytes_count{method=\"GET\",route=\"/stream\",status=\"200\"} 1"
        ));
    }
}
