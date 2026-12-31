//! ant-bouncer: mutual TLS in front of a program that can't serve it, like ebpf_exporter. The
//! program listens on 127.0.0.1 only; ant-bouncer takes its place on the network, on the project's
//! `bouncer` port, as the service's identity, and forwards each request its callers make
//! (docs/design/2026-12-13-mtls.md, ant-bouncer).

use std::sync::Arc;

use ant_library::{
    http::reqwest,
    sd::Role,
    tls::{Callers, Files, Mtls},
};
use anthill_manifest::AnthillManifest;
use anyhow::Context;
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    response::{IntoResponse, Response},
};
use futures_util::TryStreamExt;
use http::{StatusCode, header};
use tracing::warn;

/// Headers about one connection, which a proxy doesn't pass on (RFC 9110, 7.6.1).
const HOP_BY_HOP: [header::HeaderName; 6] = [
    header::CONNECTION,
    header::PROXY_AUTHENTICATE,
    header::PROXY_AUTHORIZATION,
    header::TE,
    header::TRAILER,
    header::TRANSFER_ENCODING,
];

struct Program {
    client: reqwest::Client,
    port: u16,
}

/// Serves `listener` over mutual TLS as `manifest`'s project, in `role`, with its identity's
/// `files`. Each request goes to the port ant-bouncer is in front of, on 127.0.0.1, until systemd
/// stops it.
pub async fn serve(
    listener: tokio::net::TcpListener,
    files: Files,
    manifest: &AnthillManifest,
    role: Role,
) -> Result<(), anyhow::Error> {
    let to = manifest
        .behind_bouncer()
        .with_context(|| format!("{} has no bouncer port", manifest.project))?;
    let program = Arc::new(Program {
        client: reqwest::Client::builder().no_proxy().build()?,
        port: to,
    });
    let router = Router::new().fallback(forward).with_state(program);
    let mtls = Mtls::new(&manifest.project, files, callers(manifest, role, to));
    ant_library::serve::serve_mtls(listener, router, mtls).await
}

/// Who may call the port `to`: the project's callers, in its role, and ant-monitor alone too
/// when it's the metrics port, as on a port the project served itself.
fn callers(manifest: &AnthillManifest, role: Role, to: u16) -> Callers {
    let entries = manifest
        .tls
        .as_ref()
        .map(|tls| tls.callers.clone())
        .unwrap_or_default();
    let callers = Callers::new(entries, role.as_str());
    let metrics = manifest
        .ports
        .as_ref()
        .and_then(|ports| ports.metrics.as_ref())
        .map(|metrics| metrics.port());
    match metrics == Some(to) {
        true => callers.or(ant_library::metrics::scrapers()),
        false => callers,
    }
}

/// `req` to the program, and its answer back, both streamed.
async fn forward(State(program): State<Arc<Program>>, req: Request) -> Response {
    let path = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str())
        .unwrap_or("/");
    let url = format!("http://127.0.0.1:{}{path}", program.port);
    let mut headers = req.headers().clone();
    for name in HOP_BY_HOP.iter() {
        headers.remove(name);
    }
    // The host the caller asked for, as nginx passes it on: Grafana refuses a script whose Origin
    // isn't it. HTTP/2 carries it in the URI rather than a header.
    if !headers.contains_key(header::HOST) {
        if let Some(host) = req
            .uri()
            .authority()
            .and_then(|a| header::HeaderValue::from_str(a.as_str()).ok())
        {
            headers.insert(header::HOST, host);
        }
    }
    let sent = program
        .client
        .request(req.method().clone(), &url)
        .headers(headers)
        .body(reqwest::Body::wrap_stream(
            req.into_body().into_data_stream(),
        ))
        .send()
        .await;
    let answer = match sent {
        Ok(answer) => answer,
        Err(e) => {
            warn!(
                "ANT-ERR-230: the program at {url} didn't answer: {}",
                ant_library::errors::chain(&e)
            );
            return (StatusCode::BAD_GATEWAY, "The program didn't answer.").into_response();
        }
    };
    let mut res = Response::builder().status(answer.status());
    for (name, value) in answer.headers() {
        if !HOP_BY_HOP.contains(name) {
            res = res.header(name, value);
        }
    }
    let body = Body::from_stream(answer.bytes_stream().map_err(std::io::Error::other));
    res.body(body)
        .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
}
