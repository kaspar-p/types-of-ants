//! Serving a service's ports the way systemd starts it. With a socket unit, systemd holds the
//! ports across restarts and hands them to each process (`LISTEN_FDS`): connections queue in the
//! kernel until the next one accepts. Without one, like in dev and tests, the process binds them
//! itself. Under `Type=notify`, systemd counts the service started once it says it's ready. A
//! service with an identity serves mutual TLS on them, with [`serve_mtls`].

use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use anyhow::Context;
use axum::{body::Body, extract::State, middleware, Extension, Router};
use http::{header, HeaderValue, Request, StatusCode};
use hyper::body::Incoming;
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::{conn::auto::Builder, graceful::GracefulShutdown},
    service::TowerToHyperService,
};
use tower::ServiceExt;
use tracing::{debug, info, warn};

use crate::tls::{self, name_of, Caller, Denied, Failure, Mtls};

/// The listening sockets systemd passed this process, until each is taken.
fn inherited() -> &'static Mutex<Vec<std::net::TcpListener>> {
    static INHERITED: std::sync::OnceLock<Mutex<Vec<std::net::TcpListener>>> =
        std::sync::OnceLock::new();
    INHERITED.get_or_init(|| {
        let mut fds = listenfd::ListenFd::from_env();
        let listeners = (0..fds.len())
            .filter_map(|i| match fds.take_tcp_listener(i) {
                Ok(listener) => listener,
                Err(e) => {
                    warn!(
                        "ANT-ERR-184: systemd passed fd {i}, not a TCP listener: {}",
                        crate::errors::chain(&e)
                    );
                    None
                }
            })
            .collect();
        Mutex::new(listeners)
    })
}

/// A listener on `port`: the socket systemd holds for it, or one bound now when there's none.
pub async fn listener(port: u16) -> Result<tokio::net::TcpListener, anyhow::Error> {
    let passed = {
        let mut inherited = inherited().lock().expect("inherited listeners poisoned");
        let found = inherited
            .iter()
            .position(|l| l.local_addr().is_ok_and(|a| a.port() == port));
        found.map(|i| inherited.remove(i))
    };
    match passed {
        Some(listener) => {
            info!("Listening on {port} from systemd's socket");
            listener.set_nonblocking(true)?;
            Ok(tokio::net::TcpListener::from_std(listener)?)
        }
        None => {
            let addr = SocketAddr::from(([0, 0, 0, 0], port));
            info!("Binding {addr}");
            tokio::net::TcpListener::bind(addr)
                .await
                .with_context(|| format!("bind {addr}"))
        }
    }
}

/// Tells systemd the service is ready: started up and listening. Outside systemd, nothing.
pub fn ready() {
    if let Err(e) = sd_notify::notify(false, &[sd_notify::NotifyState::Ready]) {
        warn!(
            "ANT-ERR-185: couldn't tell systemd the service is ready: {}",
            crate::errors::chain(&e)
        );
    }
}

/// How long a stopping process keeps serving the connections it accepted: one accepted just
/// before the stop has its request on the way, and a client reusing an idle connection may be
/// sending one.
const GRACE: Duration = Duration::from_millis(500);

/// Serves `router` from `listener` until systemd stops the service. Call it once everything else
/// has started: it reports the service ready. On SIGTERM it stops accepting, leaving new
/// connections queued on systemd's socket for the next process. It answers its own connections'
/// requests for [`GRACE`] more, each with `Connection: close` so no client sends another on it,
/// then finishes the requests in flight and returns.
///
/// A service whose anthill.json names callers serves them mutual TLS as its identity, see
/// [`serve_in`].
pub async fn serve(listener: tokio::net::TcpListener, router: Router) -> Result<(), anyhow::Error> {
    serve_in(
        listener,
        router,
        &std::env::current_dir()?,
        crate::tls::Files::from_env(),
    )
    .await
}

/// [`serve`] from the installation `dir`, ant-host-agent's, the service's working directory, as
/// `identity`: mutual TLS to the callers its anthill.json names, and plain HTTP for a service
/// without an identity or callers (`tls::serving_in`).
pub async fn serve_in(
    listener: tokio::net::TcpListener,
    router: Router,
    dir: &std::path::Path,
    identity: Option<crate::tls::Files>,
) -> Result<(), anyhow::Error> {
    let mtls = crate::tls::serving_in(dir, identity)?;
    if let Some(mtls) = &mtls {
        info!("Serving mutual TLS as {}", mtls.service());
    }
    run(listener, router, mtls.map(Arc::new)).await
}

/// How long a caller has to finish its handshake.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// [`serve`], with mutual TLS on every connection: the handshake presents the service's
/// certificate and refuses a caller without one from the roots. A caller `mtls` doesn't admit
/// gets 403 for every request, logged with its name; an admitted one's requests carry its
/// [`Caller`].
pub async fn serve_mtls(
    listener: tokio::net::TcpListener,
    router: Router,
    mtls: Mtls,
) -> Result<(), anyhow::Error> {
    run(listener, router, Some(Arc::new(mtls))).await
}

async fn run(
    listener: tokio::net::TcpListener,
    router: Router,
    mtls: Option<Arc<Mtls>>,
) -> Result<(), anyhow::Error> {
    ready();
    accept(listener, router, mtls).await
}

/// A port besides the service's own, like its metrics': served the same way, but the service
/// isn't ready for it.
pub(crate) async fn serve_another(
    listener: tokio::net::TcpListener,
    router: Router,
    mtls: Option<Mtls>,
) -> Result<(), anyhow::Error> {
    accept(listener, router, mtls.map(Arc::new)).await
}

async fn accept(
    listener: tokio::net::TcpListener,
    router: Router,
    mtls: Option<Arc<Mtls>>,
) -> Result<(), anyhow::Error> {
    let stopping = Arc::new(AtomicBool::new(false));
    let router = router.layer(middleware::from_fn_with_state(
        stopping.clone(),
        close_when_stopping,
    ));
    let graceful = GracefulShutdown::new();
    let builder = Builder::new(TokioExecutor::new());
    let mut terminated = std::pin::pin!(terminated());
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let stream = match accepted {
                    Ok((stream, _)) => stream,
                    Err(e) => {
                        // Like running out of file descriptors: the next accept may work.
                        warn!("ANT-ERR-186: accept failed: {}", crate::errors::chain(&e));
                        tokio::time::sleep(Duration::from_millis(10)).await;
                        continue;
                    }
                };
                let Some(mtls) = mtls.clone() else {
                    let connection = builder
                        .serve_connection_with_upgrades(TokioIo::new(stream), hyper_service(router.clone()))
                        .into_owned();
                    let connection = graceful.watch(connection);
                    tokio::spawn(async move {
                        if let Err(e) = connection.await {
                            debug!("connection ended: {}", crate::errors::chain(&*e));
                        }
                    });
                    continue;
                };
                // The handshake happens in the connection's own task, so a slow caller holds up
                // no other.
                let (router, builder, watcher) = (router.clone(), builder.clone(), graceful.watcher());
                tokio::spawn(async move {
                    let Some((stream, router)) = handshake(&mtls, stream, router).await else {
                        return;
                    };
                    let connection = builder
                        .serve_connection_with_upgrades(TokioIo::new(stream), hyper_service(router))
                        .into_owned();
                    if let Err(e) = watcher.watch(connection).await {
                        debug!("connection ended: {}", crate::errors::chain(&*e));
                    }
                });
            }
            _ = &mut terminated => break,
        }
    }
    drop(listener);
    stopping.store(true, Ordering::Relaxed);
    tokio::time::sleep(GRACE).await;
    graceful.shutdown().await;
    info!("Drained, exiting.");
    Ok(())
}

fn hyper_service(
    router: Router,
) -> TowerToHyperService<
    tower::util::MapRequest<Router, impl FnMut(Request<Incoming>) -> Request<Body> + Clone>,
> {
    TowerToHyperService::new(router.map_request(|req: Request<Incoming>| req.map(Body::new)))
}

/// The connection after its handshake, with the router its caller gets: `router` for one `mtls`
/// admits, carrying its [`Caller`], or one answering 403 to everything. None when the handshake
/// failed, which closes the connection.
async fn handshake(
    mtls: &Mtls,
    stream: tokio::net::TcpStream,
    router: Router,
) -> Option<(
    tokio_rustls::server::TlsStream<tokio::net::TcpStream>,
    Router,
)> {
    let config = match mtls.config() {
        Ok(config) => config,
        Err(e) => {
            warn!("ANT-ERR-215: can't serve TLS, reading the identity's files: {e:#}");
            return None;
        }
    };
    let accepted = tokio::time::timeout(
        HANDSHAKE,
        tokio_rustls::TlsAcceptor::from(config).accept(stream),
    )
    .await;
    let failed = |reason: &str| {
        tls::metrics()
            .handshake_failures
            .get_or_create(&Failure {
                service: mtls.service().to_string(),
                reason: reason.to_string(),
            })
            .inc();
    };
    let stream = match accepted {
        Ok(Ok(stream)) => stream,
        Ok(Err(e)) => {
            debug!("handshake failed: {}", crate::errors::chain(&e));
            failed(tls::reason(&e));
            return None;
        }
        Err(_) => {
            debug!("handshake took longer than {HANDSHAKE:?}");
            failed("timeout");
            return None;
        }
    };
    let name = stream
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|chain| chain.first())
        .and_then(name_of);
    let router = match name {
        Some(name) if mtls.callers().admits(&name) => router.layer(Extension(Caller(name))),
        name => {
            let name = name.unwrap_or_else(|| "a certificate naming no one".to_string());
            let service = mtls.service().to_string();
            // Counted per request refused: a caller that only reads the certificate, like
            // ant-host-agent's ops reads, asks for nothing.
            Router::new().fallback(move || {
                let (name, service) = (name.clone(), service.clone());
                async move {
                    warn!("ANT-ERR-216: refusing {name}, not among the service's tls.callers");
                    tls::metrics()
                        .denied
                        .get_or_create(&Denied {
                            service,
                            caller: name.clone(),
                        })
                        .inc();
                    (
                        StatusCode::FORBIDDEN,
                        format!("{name} may not call this service."),
                    )
                }
            })
        }
    };
    Some((stream, router))
}

async fn close_when_stopping(
    State(stopping): State<Arc<AtomicBool>>,
    req: axum::extract::Request,
    next: middleware::Next,
) -> axum::response::Response {
    let mut res = next.run(req).await;
    if stopping.load(Ordering::Relaxed) {
        res.headers_mut()
            .insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
    res
}

/// SIGTERM, systemd's stop, or Ctrl-C in dev.
async fn terminated() {
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("listen for SIGTERM");
    tokio::select! {
        _ = sigterm.recv() => info!("SIGTERM, draining requests in flight..."),
        _ = tokio::signal::ctrl_c() => info!("Ctrl-C, draining requests in flight..."),
    }
}
