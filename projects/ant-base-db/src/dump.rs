use std::process::Stdio;

use axum::{body::Body, response::Response};
use futures::{stream, StreamExt};
use http::StatusCode;
use tokio::{io::AsyncReadExt, process::Command};
use tokio_util::io::ReaderStream;
use tracing::{error, info};

use crate::{
    metrics::{DumpLabels, Metrics},
    state::Hand,
};

fn record(metrics: &Metrics, result: &str) {
    metrics
        .dumps
        .get_or_create(&DumpLabels {
            result: result.to_string(),
        })
        .inc();
}

/// Streams a pg_dump of the database, never touching disk. The status goes out with the first
/// bytes, so a pg_dump that fails before them is a 500, and one that fails after breaks the body.
pub async fn dump(hand: &Hand) -> Result<Response, StatusCode> {
    let database = &hand.database;
    let mut child = Command::new(&hand.pg_dump)
        .args([
            "--create",
            "--clean",
            "--if-exists",
            "--serializable-deferrable",
        ])
        .args(["--host", &database.host])
        .args(["--port", &database.port.to_string()])
        .args(["--username", &database.user])
        .args(["--dbname", &database.name])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // The caller hanging up drops the body, and with it the dump.
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| {
            error!(
                "ANT-ERR-189: running {}: {}",
                hand.pg_dump.display(),
                ant_library::errors::chain(&e)
            );
            record(&hand.metrics, "failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    // Read alongside stdout, so a pg_dump with a lot to say never blocks on a full pipe.
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let stderr = tokio::spawn(async move {
        let mut out = String::new();
        let _ = stderr.read_to_string(&mut out).await;
        out
    });

    let mut stdout = ReaderStream::new(child.stdout.take().expect("stdout is piped"));
    let first = match stdout.next().await {
        Some(Ok(bytes)) => bytes,
        Some(Err(e)) => {
            error!(
                "ANT-ERR-190: reading pg_dump's output: {}",
                ant_library::errors::chain(&e)
            );
            record(&hand.metrics, "failed");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
        None => {
            let status = child.wait().await;
            let stderr = stderr.await.unwrap_or_default();
            error!("ANT-ERR-191: pg_dump wrote nothing and exited {status:?}: {stderr}");
            record(&hand.metrics, "failed");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    info!("Dumping {}...", database.name);

    let name = database.name.clone();
    let metrics = hand.metrics.clone();
    let finished = stream::once(async move {
        let status = child.wait().await?;
        let stderr = stderr.await.unwrap_or_default();
        if status.success() {
            info!("Dumped {name}.");
            record(&metrics, "complete");
            Ok(None)
        } else {
            error!("ANT-ERR-192: pg_dump of {name} failed partway, {status}: {stderr}");
            record(&metrics, "failed");
            Err(std::io::Error::other(format!("pg_dump {status}")))
        }
    })
    .filter_map(|r| async move { r.transpose() });

    let bytes = hand.metrics.dump_bytes.clone();
    let body = stream::once(async move { Ok(first) })
        .chain(stdout)
        .inspect(move |chunk| {
            if let Ok(chunk) = chunk {
                bytes.inc_by(chunk.len() as u64);
            }
        })
        .chain(finished);

    Ok(Response::new(Body::from_stream(body)))
}
