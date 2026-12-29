//! `ant-db-hand health`, its container's health check: the image's own, inherited from the
//! Postgres image, asks a Postgres in the same container, which the hand's has none of.

use anyhow::{ensure, Context};
use ant_library::{
    http::reqwest,
    tls::{self, Files},
};

/// Asks the hand serving on this host's `port` for its /ping: as `identity`, the database's, the
/// hand's own, over mutual TLS, or over plain HTTP for a hand without one.
pub async fn check(port: u16, identity: Option<Files>) -> Result<(), anyhow::Error> {
    let (client, url) = match identity {
        Some(files) => {
            let name = files.name()?;
            (
                tls::client(&files, "127.0.0.1")?,
                format!("https://{name}:{port}/ping"),
            )
        }
        None => (reqwest::Client::new(), format!("http://127.0.0.1:{port}/ping")),
    };
    let res = client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("GET {url}"))?;
    ensure!(
        res.status().is_success(),
        "GET {url} returned {}",
        res.status()
    );
    Ok(())
}
