//! `ant-db-hand health`, its container's health check: the image's own, inherited from the
//! Postgres image, asks a Postgres in the same container, which the hand's has none of.

use anyhow::{ensure, Context};

/// Asks the hand serving at `base_url`, like `http://127.0.0.1:3273`, for its /ping.
pub async fn check(base_url: &str) -> Result<(), anyhow::Error> {
    let url = format!("{base_url}/ping");
    let res = reqwest::get(&url)
        .await
        .with_context(|| format!("GET {url}"))?;
    ensure!(
        res.status().is_success(),
        "GET {url} returned {}",
        res.status()
    );
    Ok(())
}
