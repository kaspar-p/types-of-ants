//! Pages of a listing, as `ant_archive_client::pages` describes them. A `next_token` is the sort
//! key of the last item on the page before, as base64url JSON: opaque to callers, and unsigned, so
//! a caller can make one, which starts a page anywhere it could already list.

use ant_archive_client::pages::{NEXT_TOKEN_HEADER, PAGE_SIZE, PageQuery};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use http::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::AntArchiveError;

#[derive(Serialize, Deserialize)]
struct Cursor<K> {
    after: K,
}

/// What a request asks a listing sorted by `K` for.
pub enum Page<K> {
    /// Every item, for a caller from before the listing paged.
    Everything,
    /// A page of items sorted after this, or the first page.
    After(Option<K>),
}

impl<K: Serialize + DeserializeOwned> Page<K> {
    /// A listing that always pages: no `next_token` is the first page.
    pub fn paged(query: &PageQuery) -> Result<Self, AntArchiveError> {
        Self::decode(query.next_token.as_deref().unwrap_or_default())
    }

    /// A listing that answered everything before it paged, and still does without a
    /// `next_token`.
    pub fn opt_in(query: &PageQuery) -> Result<Self, AntArchiveError> {
        match &query.next_token {
            None => Ok(Page::Everything),
            Some(token) => Self::decode(token),
        }
    }

    fn decode(token: &str) -> Result<Self, AntArchiveError> {
        if token.is_empty() {
            return Ok(Page::After(None));
        }
        let malformed = || AntArchiveError::BadRequest("next_token is malformed".to_string());
        let json = URL_SAFE_NO_PAD.decode(token).map_err(|_| malformed())?;
        let cursor: Cursor<K> = serde_json::from_slice(&json).map_err(|_| malformed())?;
        Ok(Page::After(Some(cursor.after)))
    }

    pub fn after(&self) -> Option<&K> {
        match self {
            Page::Everything | Page::After(None) => None,
            Page::After(Some(after)) => Some(after),
        }
    }

    /// Items to ask the database for: one past a page, to know whether there's another.
    pub fn limit(&self) -> Option<i64> {
        match self {
            Page::Everything => None,
            Page::After(_) => Some(PAGE_SIZE as i64 + 1),
        }
    }

    /// Cuts `items`, as `limit` asked for them, to the page, and returns the response's headers:
    /// the next page's token, if there is a next page.
    pub fn finish<T>(
        &self,
        items: &mut Vec<T>,
        sort_key: impl Fn(&T) -> K,
    ) -> Result<HeaderMap, AntArchiveError> {
        let mut headers = HeaderMap::new();
        if matches!(self, Page::Everything) || items.len() <= PAGE_SIZE {
            return Ok(headers);
        }

        items.truncate(PAGE_SIZE);
        let last = items.last().expect("a page is full");
        let json = serde_json::to_vec(&Cursor {
            after: sort_key(last),
        })
        .map_err(|e| AntArchiveError::InternalServerError("ANT-ERR-210", Some(e.into())))?;
        let token = HeaderValue::from_str(&URL_SAFE_NO_PAD.encode(json))
            .map_err(|e| AntArchiveError::InternalServerError("ANT-ERR-211", Some(e.into())))?;
        headers.insert(NEXT_TOKEN_HEADER, token);
        Ok(headers)
    }
}
