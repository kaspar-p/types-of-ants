//! `GET /buckets`, `/m/nodes`, `/m/objects` and `/m/chunks` answer `PAGE_SIZE` at a time to a
//! caller that sends `?next_token=`, empty for the first page. The response's `x-ant-next-token`
//! header is the next page's token, and there's none on the last page.
//!
//! `/buckets` and `/m/objects` answer everything at once to a caller that sends no `next_token`,
//! as they did before they paged.

use serde::{Deserialize, Serialize};

pub const PAGE_SIZE: usize = 100;

/// The response header holding the next page's `next_token`.
pub const NEXT_TOKEN_HEADER: &str = "x-ant-next-token";

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct PageQuery {
    /// Opaque: a page's `x-ant-next-token`, or empty for the first page.
    pub next_token: Option<String>,
}
