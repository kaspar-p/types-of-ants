use ant_archive_client::metadata::ObjectMetadata;
use axum::{
    Json,
    extract::{Path, State},
};

use super::list_objects::object_metadata;
use crate::{AntArchiveError, AntArchiveState, auth};

/// `GET /m/object/{object_id}`: any object, current, overwritten, deleted or still uploading.
pub async fn get_object_metadata(
    State(state): State<AntArchiveState>,
    auth: auth::BearerClaims,
    Path(object_id): Path<String>,
) -> Result<Json<ObjectMetadata>, AntArchiveError> {
    auth::require_read_all_metadata(&auth)?;

    let object = state
        .db
        .get_object_metadata(&object_id)
        .await?
        .ok_or(AntArchiveError::ObjectNotFound(object_id))?;

    Ok(Json(object_metadata(object)))
}
