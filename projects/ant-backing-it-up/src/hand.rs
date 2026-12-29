//! A database's dump, from its hand: the container next to it, on its image, whose pg_dump is the
//! server's own.

use std::{path::Path, sync::Arc};

use ant_library::{
    http::{self, reqwest},
    sd::reader::ServiceDiscovery,
    tls::Files,
};
use futures::StreamExt;
use tokio::io::AsyncWriteExt;

#[derive(Debug, thiserror::Error)]
pub enum HandError {
    #[error("finding {0}'s hand")]
    Find(String, #[source] http::Error),
    #[error("asking the hand for a dump")]
    Request(#[source] reqwest::Error),
    #[error("the hand answered {0}")]
    Status(reqwest::StatusCode),
    #[error("receiving the dump")]
    Transfer(#[source] reqwest::Error),
    #[error("writing the dump")]
    Write(#[source] std::io::Error),
}

/// Dumps `database` to `file`, through its hand in Consul, as `identity`, this service's. Returns
/// the dump's size.
pub async fn dump(
    sd: &Arc<ServiceDiscovery>,
    identity: Option<Files>,
    database: &str,
    file: &Path,
) -> Result<u64, HandError> {
    let request = http::Client::hand(sd.clone(), database, identity)
        .get("/dump")
        .await
        .map_err(|e| HandError::Find(database.to_string(), e))?;
    dump_from(request, file).await
}

/// Streams the dump `request` answers with into `file`. A dump that doesn't arrive whole leaves no
/// file.
pub async fn dump_from(request: reqwest::RequestBuilder, file: &Path) -> Result<u64, HandError> {
    let res = request.send().await.map_err(HandError::Request)?;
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
