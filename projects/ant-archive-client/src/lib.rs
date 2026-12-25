//! ant-archive's client, and what its API sends and takes, which ant-archive serves. The wire stays
//! backwards compatible: a field added to a response is read as its default from an ant-archive
//! that doesn't send it yet, and a listing only pages for a caller that asks to.

use std::sync::Arc;

pub mod buckets;
pub mod metadata;
pub mod objects;
pub mod pages;
pub mod vacuum;

pub use objects::MAX_OBJECT_BYTES;

use ant_library::sd::reader::ServiceDiscovery;
use metadata::{ListObjectsResponse, ObjectMetadata};
use pages::NEXT_TOKEN_HEADER;
use reqwest::{Client, StatusCode, Url};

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

    #[error("Error: ant-archive's endpoint {0} isn't a base URL.")]
    BaseUrl(String),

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

    /// ant-archive's URL for `route` then `key`, each segment percent-encoded: a key's `?`, `#`
    /// or `%` stay part of the key, its `/` still separate segments as ant-archive's `{*key}`
    /// routes take them.
    async fn url(&self, route: &[&str], key: &str) -> Result<Url, AntArchiveClientError> {
        let endpoint = self
            .sd
            .resolve("ant-archive")
            .await
            .ok_or(AntArchiveClientError::AntArchiveNotFound)?;

        let base = format!("http://{}:{}", endpoint.address, endpoint.port);
        let mut url =
            Url::parse(&base).map_err(|_| AntArchiveClientError::BaseUrl(base.clone()))?;
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| AntArchiveClientError::BaseUrl(base.clone()))?;
            segments.extend(route);
            if !key.is_empty() {
                segments.extend(key.split('/'));
            }
        }
        Ok(url)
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
            .put(self.url(&["o", bucket], key).await?)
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

    /// The bucket's current objects whose key starts with `key_prefix`, sorted by key, every page
    /// of them.
    pub async fn list_objects(
        &self,
        bucket: &str,
        key_prefix: &str,
    ) -> Result<Vec<ObjectMetadata>, AntArchiveClientError> {
        let mut objects = vec![];
        // Empty for the first page: without one, ant-archive answers everything at once.
        let mut next_token = String::new();
        loop {
            let mut url = self.url(&["m", "objects", bucket], key_prefix).await?;
            url.query_pairs_mut().append_pair("next_token", &next_token);

            let res = self
                .client
                .get(url)
                .bearer_auth(&self.token)
                .send()
                .await?
                .error_for_status()?;
            let next = res
                .headers()
                .get(NEXT_TOKEN_HEADER)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            let page: ListObjectsResponse = res.json().await?;
            objects.extend(page.objects);

            match next {
                Some(token) => next_token = token,
                None => return Ok(objects),
            }
        }
    }

    pub async fn get_object(
        &self,
        bucket: &str,
        key: &str,
    ) -> Result<Option<Vec<u8>>, AntArchiveClientError> {
        let res = self
            .client
            .get(self.url(&["o", bucket], key).await?)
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
            .delete(self.url(&["o", bucket], key).await?)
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
