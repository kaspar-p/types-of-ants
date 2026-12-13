//! Serving a service's ports the way systemd starts it. With a socket unit, systemd holds the
//! ports across restarts and hands them to each process (`LISTEN_FDS`): connections queue in the
//! kernel until the next one accepts. Without one, like in dev and tests, the process binds them
//! itself. Under `Type=notify`, systemd counts the service started once it says it's ready.

use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use anyhow::Context;
use axum::{body::Body, extract::State, middleware, Router};
use http::{header, HeaderValue, Request};
use hyper::body::Incoming;
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::{conn::auto::Builder, graceful::GracefulShutdown},
    service::TowerToHyperService,
};
use tower::ServiceExt;
use tracing::{debug, info, warn};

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
                    warn!("ANT-ERR-184: systemd passed fd {i}, not a TCP listener: {e}");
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
        warn!("ANT-ERR-185: couldn't tell systemd the service is ready: {e}");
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
pub async fn serve(listener: tokio::net::TcpListener, router: Router) -> Result<(), anyhow::Error> {
    ready();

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
                        warn!("ANT-ERR-186: accept failed: {e}");
                        tokio::time::sleep(Duration::from_millis(10)).await;
                        continue;
                    }
                };
                let service = TowerToHyperService::new(
                    router.clone().map_request(|req: Request<Incoming>| req.map(Body::new)),
                );
                let connection = builder
                    .serve_connection_with_upgrades(TokioIo::new(stream), service)
                    .into_owned();
                let connection = graceful.watch(connection);
                tokio::spawn(async move {
                    if let Err(e) = connection.await {
                        debug!("connection ended: {e}");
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
