use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    /// World-readable, on the public internet?
    Public,
    /// Internally-readable, ANY authenticated valid authenticated client can read. So anyone registered in the system.
    Internal,
    /// Internally-readable, but the calling client has to match the owner of the bucket exactly.
    Private,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Bucket {
    pub bucket_id: String,
    pub visibility: Visibility,
}

/// The caller's own buckets, or every bucket for a client that can read all metadata. Sorted by
/// `bucket_id`.
#[derive(Debug, Serialize, Deserialize)]
pub struct BucketList {
    pub buckets: Vec<Bucket>,
}
