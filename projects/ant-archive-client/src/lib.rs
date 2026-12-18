use std::sync::Arc;

use ant_archive::routes::metadata::list_objects::ListObjectsResponse;
pub use ant_archive::routes::objects::MAX_OBJECT_BYTES;
use ant_library::sd::reader::ServiceDiscovery;
use reqwest::{Client, StatusCode};

#[derive(Clone)]
pub struct AntArchiveClient {
    client: Client,
    sd: Arc<ServiceDiscovery>,
    token: String,
}

#[derive(Debug, thiserror::Error)]
pub enum AntArchiveClientError {
    #[error("Error: request failed to ant-archive: {0}")]
    Connection(#[from] reqwest::Error),

    #[error("Error: no endpoint for ant-archive found in service discovery.")]
    AntArchiveNotFound,

    #[error("Error: reading what's uploaded: {0}")]
    File(#[from] std::io::Error),

    #[error("Error({status}): {method} failed for {bucket} {key}: {body}")]
    ObjectRequestFailed {
        status: StatusCode,
        method: String,
        bucket: String,
        key: String,
        body: String,
    },
}

impl AntArchiveClient {
    pub fn new(sd: Arc<ServiceDiscovery>, token: impl Into<String>) -> Self {
        Self {
            client: Client::new(),
            sd,
            token: token.into(),
        }
    }

    async fn url(&self) -> Result<String, AntArchiveClientError> {
        let endpoint = self
            .sd
            .resolve("ant-archive")
            .await
            .ok_or(AntArchiveClientError::AntArchiveNotFound)?;

        Ok(format!("http://{}:{}", endpoint.address, endpoint.port))
    }

    /// Stores an object as `body` yields it, `length` bytes in all. ant-archive places the
    /// object's shards by that Content-Length before the first byte arrives, so the body never
    /// has to be in memory whole: a file read in chunks with tokio_util's ReaderStream streams,
    /// bytes already in memory are a stream of one.
    pub async fn put_object<S>(
        &self,
        bucket: &str,
        key: &str,
        body: S,
        length: u64,
    ) -> Result<(), AntArchiveClientError>
    where
        S: futures_core::TryStream + Send + 'static,
        S::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
        bytes::Bytes: From<S::Ok>,
    {
        let res = self
            .client
            .put(format!("{}/o/{}/{}", self.url().await?, bucket, key))
            .bearer_auth(&self.token)
            .header(reqwest::header::CONTENT_LENGTH, length)
            .body(reqwest::Body::wrap_stream(body))
            .send()
            .await?;

        let status = res.status();
        let body = res
            .text()
            .await
            .unwrap_or("<error failed to deserialize response>".to_string());

        if status == StatusCode::CREATED {
            Ok(())
        } else {
            Err(AntArchiveClientError::ObjectRequestFailed {
                method: "PUT".to_string(),
                bucket: bucket.to_string(),
                key: key.to_string(),
                status,
                body,
            })
        }
    }

    pub async fn list_objects(
        &self,
        bucket: &str,
        key_prefix: &str,
    ) -> Result<ListObjectsResponse, AntArchiveClientError> {
        let res = self
            .client
            .get(format!(
                "{}/m/objects/{}/{}",
                self.url().await?,
                bucket,
                key_prefix
            ))
            .bearer_auth(&self.token)
            .send()
            .await?
            .error_for_status()?;

        let body = res.json().await?;
        Ok(body)
    }

    pub async fn get_object(
        &self,
        bucket: &str,
        key: &str,
    ) -> Result<Option<Vec<u8>>, AntArchiveClientError> {
        let res = self
            .client
            .get(format!("{}/o/{}/{}", self.url().await?, bucket, key))
            .bearer_auth(&self.token)
            .send()
            .await?;

        let status = res.status();
        let body = res.bytes().await?;

        match status {
            StatusCode::OK => Ok(Some(body.to_vec())),
            StatusCode::NOT_FOUND => Ok(None),
            s => Err(AntArchiveClientError::ObjectRequestFailed {
                method: "GET".to_string(),
                bucket: bucket.to_string(),
                key: key.to_string(),
                status: s,
                body: String::from_utf8(body.to_vec())
                    .unwrap_or("<error failed to deserialize response>".to_string()),
            }),
        }
    }

    pub async fn delete(&self, bucket: &str, key: &str) -> Result<bool, AntArchiveClientError> {
        let res = self
            .client
            .delete(format!("{}/o/{}/{}", self.url().await?, bucket, key))
            .bearer_auth(&self.token)
            .send()
            .await?;

        let status = res.status();
        let body = res
            .text()
            .await
            .unwrap_or("<error failed to deserialize response>".to_string());

        match status {
            StatusCode::OK => Ok(true),
            StatusCode::NOT_FOUND => Ok(false),
            s => Err(AntArchiveClientError::ObjectRequestFailed {
                method: "DELETE".to_string(),
                bucket: bucket.to_string(),
                key: key.to_string(),
                status: s,
                body,
            }),
        }
    }
}
