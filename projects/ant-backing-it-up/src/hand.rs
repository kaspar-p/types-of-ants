//! A database's dump, from its hand: the container next to it, on its image, whose pg_dump is the
//! server's own.

use std::path::Path;

use ant_library::sd::reader::ServiceDiscovery;
use futures::StreamExt;
use tokio::io::AsyncWriteExt;

#[derive(Debug, thiserror::Error)]
pub enum HandError {
    #[error("no {0} hand in Consul")]
    NoHand(String),
    #[error("finding {0}'s hand")]
    Discovery(String, #[source] anyhow::Error),
    #[error("asking the hand for a dump")]
    Request(#[source] reqwest::Error),
    #[error("the hand answered {0}")]
    Status(reqwest::StatusCode),
    #[error("receiving the dump")]
    Transfer(#[source] reqwest::Error),
    #[error("writing the dump")]
    Write(#[source] std::io::Error),
}

/// Dumps `database` to `file`, through its hand in Consul. Returns the dump's size.
pub async fn dump(
    sd: &ServiceDiscovery,
    client: &reqwest::Client,
    token: &str,
    database: &str,
    file: &Path,
) -> Result<u64, HandError> {
    let hand = sd
        .resolve_hand(database)
        .await
        .map_err(|e| HandError::Discovery(database.to_string(), e))?
        .ok_or_else(|| HandError::NoHand(database.to_string()))?;

    dump_from(
        client,
        &format!("http://{}:{}/dump", hand.address, hand.port),
        token,
        file,
    )
    .await
}

/// Streams the dump at `url` into `file`. A dump that doesn't arrive whole leaves no file.
pub async fn dump_from(
    client: &reqwest::Client,
    url: &str,
    token: &str,
    file: &Path,
) -> Result<u64, HandError> {
    let res = client
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(HandError::Request)?;
    if !res.status().is_success() {
        return Err(HandError::Status(res.status()));
    }

    let written = write(res, file).await;
    if written.is_err() {
        // Gone already if it was never created.
        let _ = tokio::fs::remove_file(file).await;
    }
    written
}

/// Streamed, never held whole: a dump is most of a gigabyte, on a host with 2GB.
async fn write(res: reqwest::Response, file: &Path) -> Result<u64, HandError> {
    let mut out = tokio::fs::File::create(file)
        .await
        .map_err(HandError::Write)?;
    let mut body = res.bytes_stream();
    let mut size = 0u64;
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(HandError::Transfer)?;
        out.write_all(&chunk).await.map_err(HandError::Write)?;
        size += chunk.len() as u64;
    }
    out.flush().await.map_err(HandError::Write)?;
    Ok(size)
}
