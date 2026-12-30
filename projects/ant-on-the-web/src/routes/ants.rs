use crate::{
    err::{AntOnTheWebError, ValidationError, ValidationMessage},
    routes::lib::{
        auth::{authenticate, authenticate_admin, optional_strict_authenticate},
        response::AntOnTheWebResponse,
    },
    state::{ApiRoutes, ApiState, InnerApiState},
};
use ant_data_farm::users::UserId;
use ant_library::routes::Routes;
use axum::{
    body::Bytes,
    extract::{Query, State},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json,
};
use chrono::{DateTime, Utc};
use http::header::CONTENT_TYPE;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use super::lib::auth::{optional_authenticate, AuthClaims};

pub use ant_data_farm::ants::{Ant, AntId, AntStatus};
pub use ant_data_farm::releases::{AntReleaseRequest, Release};

const PAGE_SIZE: usize = 1_000_usize;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllAntsResponse {
    pub ants: Vec<Ant>,
}
async fn all_ants(
    State(InnerApiState { dao, .. }): ApiState,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let ants = dao.ants.get_all().await?;
    Ok(AntOnTheWebResponse::AllAntsResponse(AllAntsResponse {
        ants,
    }))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pagination {
    page: i32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreleasedAntsResponse {
    pub ants: Vec<Ant>,
}

async fn unreleased_ants(
    State(InnerApiState { dao, .. }): ApiState,
    query: Query<Pagination>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let offset = page_offset(query.page)?;
    let ants = dao.ants.get_unreleased(PAGE_SIZE, offset).await?;
    if ants.is_empty() {
        return Err(AntOnTheWebError::NoSuchPage { page: query.page });
    }

    Ok(AntOnTheWebResponse::UnreleasedAntsResponse(
        UnreleasedAntsResponse { ants },
    ))
}

/// The number of ants before `page`, a page that can't exist is no such page.
fn page_offset(page: i32) -> Result<usize, AntOnTheWebError> {
    usize::try_from(page)
        .ok()
        .and_then(|p| p.checked_mul(PAGE_SIZE))
        .ok_or(AntOnTheWebError::NoSuchPage { page })
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclinedAntsRequest {
    pub page: i32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclinedAntsResponse {
    pub ants: Vec<Ant>,
    pub has_next_page: bool,
}

async fn declined_ants(
    State(InnerApiState { dao, .. }): ApiState,
    Json(req): Json<DeclinedAntsRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let offset = page_offset(req.page)?;
    // One more than a page says whether there's a next one.
    let mut ants = dao.ants.get_declined(PAGE_SIZE + 1, offset).await?;
    if ants.is_empty() {
        return Err(AntOnTheWebError::NoSuchPage { page: req.page });
    }
    let has_next_page = ants.len() > PAGE_SIZE;
    ants.truncate(PAGE_SIZE);

    Ok(AntOnTheWebResponse::DeclinedAntsResponse(
        DeclinedAntsResponse {
            ants,
            has_next_page,
        },
    ))
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ReleasedAnt {
    pub ant_id: AntId,
    pub ant_name: String,
    pub hash: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub created_by: UserId,
    pub created_by_username: String,
    pub release: Release,

    #[serde(with = "chrono::serde::ts_seconds_option")]
    pub favorited_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasedAntsResponse {
    pub ants: Vec<ReleasedAnt>,
    /// Always false: every released ant is in the one response. A frontend still asking for
    /// pages, like one deployed before this, stops after its first.
    pub has_next_page: bool,
}
/// Every released ant at once: the site shows all of them, and a page cost the same query as all.
/// They're from memory; a logged-in visitor's favorites are read for them.
async fn released_ants(
    auth: Option<AuthClaims>,
    State(InnerApiState { dao, released, .. }): ApiState,
) -> Result<Response, AntOnTheWebError> {
    let user = optional_strict_authenticate(auth.as_ref(), &dao).await?;
    let answers = released.get().await?;

    let Some(user) = user else {
        return Ok(json(answers.released.clone()));
    };
    let favorites: HashMap<AntId, DateTime<Utc>> = dao
        .ants
        .get_favorites(&user.user_id)
        .await?
        .into_iter()
        .collect();
    let ants = answers
        .ants
        .iter()
        .map(|ant| ReleasedAnt {
            favorited_at: favorites.get(&ant.ant_id).copied(),
            ..ant.clone()
        })
        .collect();
    Ok(
        AntOnTheWebResponse::ReleasedAntsResponse(ReleasedAntsResponse {
            ants,
            has_next_page: false,
        })
        .into_response(),
    )
}

/// An answer already JSON, like the ones from memory.
fn json(body: Bytes) -> Response {
    ([(CONTENT_TYPE, "application/json")], body).into_response()
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
pub struct LatestReleaseResponse {
    pub release: Release,
}
async fn latest_release(
    State(InnerApiState { dao, .. }): ApiState,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let latest_release = dao
        .releases
        .get_latest_release()
        .await?
        .ok_or(AntOnTheWebError::NoSuchResource)?;

    Ok(AntOnTheWebResponse::LatestReleaseResponse(
        LatestReleaseResponse {
            release: latest_release,
        },
    ))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetReleaseRequest {
    pub release: i32,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GetReleaseResponse {
    pub release: Release,
}

async fn get_release(
    State(InnerApiState { dao, .. }): ApiState,
    Json(req): Json<GetReleaseRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let release = dao
        .releases
        .get_release(req.release)
        .await?
        .ok_or(AntOnTheWebError::NoSuchResource)?;

    Ok(AntOnTheWebResponse::GetReleaseResponse(
        GetReleaseResponse { release },
    ))
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CreateReleaseRequest {
    pub label: String,
    pub ants: Vec<AntReleaseRequest>,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CreateReleaseResponse {
    pub release: i32,
}

async fn create_release(
    auth: AuthClaims,
    State(InnerApiState { dao, released, .. }): ApiState,
    Json(req): Json<CreateReleaseRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let user = authenticate_admin(&auth, &dao).await?;

    {
        let mut validations: Vec<ValidationMessage> = vec![];
        if req.ants.len() == 0 {
            validations.push(ValidationMessage::new("ants", "Ants cannot be empty."));
        }

        if req.ants.len() > 256 {
            validations.push(ValidationMessage::new(
                "ants",
                "Ants too long, cannot exceed 256.",
            ));
        }

        for ant_req in &req.ants {
            if req
                .ants
                .iter()
                .filter(|&ant| ant.ant_id == ant_req.ant_id)
                .count()
                > 1
            {
                validations.push(ValidationMessage::new(
                    "ants",
                    format!("Ant {} suggested more than once.", ant_req.ant_id),
                ));
            }

            let ant = dao.ants.get_one_by_id(&ant_req.ant_id).await?;
            match ant {
                None => {
                    validations.push(ValidationMessage::new(
                        "ants",
                        format!("No such ant: {}", ant_req.ant_id),
                    ));
                }
                Some(ant) => match ant.status {
                    AntStatus::Unreleased => {}
                    status => validations.push(ValidationMessage::new(
                        "ants",
                        format!(
                            "Only unreleased ants may be suggested, ant {} is {}",
                            ant_req.ant_id, status
                        ),
                    )),
                },
            }

            if let Some(content) = &ant_req.overwrite_content {
                validate_suggested_content(&content).map(|e| validations.push(e));
            }
        }

        if validations.len() > 0 {
            return Err(AntOnTheWebError::ValidationError(ValidationError::many(
                validations,
            )));
        }
    }

    let release = dao
        .releases
        .make_release(&user.user_id, req.label, req.ants)
        .await?;
    released.forget();

    Ok(AntOnTheWebResponse::CreateReleaseResponse(
        CreateReleaseResponse { release },
    ))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TotalResponse {
    pub total: i64,
}
async fn total(
    State(InnerApiState { released, .. }): ApiState,
) -> Result<Response, AntOnTheWebError> {
    Ok(json(released.get().await?.total.clone()))
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LatestAntsResponse {
    #[serde(with = "chrono::serde::ts_seconds")]
    pub date: chrono::DateTime<chrono::Utc>,
    pub release: i32,
    pub ants: Vec<Ant>,
}
async fn latest_ants(
    State(InnerApiState { released, .. }): ApiState,
) -> Result<Response, AntOnTheWebError> {
    match &released.get().await?.latest {
        Some(latest) => Ok(json(latest.clone())),
        None => Err(AntOnTheWebError::NoSuchResource),
    }
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionRequest {
    #[serde(rename = "suggestionContent")]
    pub suggestion_content: String,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionResponse {
    pub ant: Ant,
}

/// Why an ant's content can't be suggested.
#[derive(Debug, PartialEq, Eq)]
pub enum SuggestedContentLength {
    TooShort,
    TooLong,
}

const MIN_SUGGESTED_CONTENT_LENGTH: usize = 3;
const MAX_SUGGESTED_CONTENT_LENGTH: usize = 100;

/// Whether `content` is long enough to be an ant, and short enough.
pub fn check_suggested_content(content: &str) -> Result<(), SuggestedContentLength> {
    if content.len() < MIN_SUGGESTED_CONTENT_LENGTH {
        Err(SuggestedContentLength::TooShort)
    } else if content.len() > MAX_SUGGESTED_CONTENT_LENGTH {
        Err(SuggestedContentLength::TooLong)
    } else {
        Ok(())
    }
}

fn validate_suggested_content(content: &str) -> Option<ValidationMessage> {
    check_suggested_content(content).err().map(|_| {
        ValidationMessage::new(
            "content",
            format!(
                "Ant content must be between {MIN_SUGGESTED_CONTENT_LENGTH} and \
                 {MAX_SUGGESTED_CONTENT_LENGTH} characters."
            ),
        )
    })
}

async fn make_suggestion(
    auth: Option<AuthClaims>,
    State(InnerApiState { dao, .. }): ApiState,
    Json(suggestion): Json<SuggestionRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let user = optional_authenticate(auth.as_ref(), &dao).await?;

    {
        let mut validations: Vec<ValidationMessage> = vec![];
        validate_suggested_content(&suggestion.suggestion_content).map(|v| validations.push(v));

        if validations.len() > 0 {
            return Err(AntOnTheWebError::ValidationError(ValidationError::many(
                validations,
            )));
        }
    }

    let ant = dao
        .ants
        .add_unreleased_ant(suggestion.suggestion_content, user.user_id, user.username)
        .await?;

    Ok(AntOnTheWebResponse::SuggestionResponse(
        SuggestionResponse { ant },
    ))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclineAntRequest {
    pub ant_id: AntId,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclineAntResponse {
    pub declined_at: DateTime<Utc>,
}

async fn decline_ant(
    auth: AuthClaims,
    State(InnerApiState { dao, .. }): ApiState,
    Json(req): Json<DeclineAntRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let user = authenticate_admin(&auth, &dao).await?;

    let declined_at = match dao.ants.get_one_by_id(&req.ant_id).await? {
        None => {
            return Err(AntOnTheWebError::ValidationError(ValidationError::one(
                ValidationMessage::new("ant_id", "No such ant."),
            )));
        }
        Some(ant) => match ant.status {
            AntStatus::Declined => Err(AntOnTheWebError::ValidationError(ValidationError::one(
                ValidationMessage::new("ant_id", format!("Ant already declined.")),
            ))),
            AntStatus::Released(_) => Err(AntOnTheWebError::ValidationError(ValidationError::one(
                ValidationMessage::new("ant_id", format!("Ant already released.")),
            ))),
            AntStatus::Unreleased => {
                let declined_at = dao.ants.decline_ant(&user.user_id, &ant.ant_id).await?;

                Ok(declined_at)
            }
        },
    }?;

    Ok(AntOnTheWebResponse::DeclineAntResponse(
        DeclineAntResponse { declined_at },
    ))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteAntRequest {
    pub ant_id: AntId,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteAntResponse {
    #[serde(with = "chrono::serde::ts_seconds")]
    pub favorited_at: DateTime<Utc>,
}

async fn favorite_ant(
    auth: AuthClaims,
    State(InnerApiState { dao, clock, .. }): ApiState,
    Json(req): Json<FavoriteAntRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let user = authenticate(&auth, &dao).await?;

    if dao.ants.get_one_by_id(&req.ant_id).await?.is_none() {
        return Err(AntOnTheWebError::ValidationError(ValidationError::one(
            ValidationMessage::new("antId", "No such ant."),
        )));
    }

    let favorited_at: DateTime<Utc> =
        match dao.ants.is_favorite_ant(&user.user_id, &req.ant_id).await? {
            Some(time) => time,
            None => {
                dao.ants
                    .favorite_ant(&user.user_id, &req.ant_id, clock.now())
                    .await?
            }
        };

    Ok(AntOnTheWebResponse::FavoriteAntResponse(
        FavoriteAntResponse { favorited_at },
    ))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnfavoriteAntRequest {
    pub ant_id: AntId,
}

async fn unfavorite_ant(
    auth: AuthClaims,
    State(InnerApiState { dao, .. }): ApiState,
    Json(req): Json<UnfavoriteAntRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let user = authenticate(&auth, &dao).await?;

    if dao.ants.get_one_by_id(&req.ant_id).await?.is_none() {
        return Err(AntOnTheWebError::ValidationError(ValidationError::one(
            ValidationMessage::new("antId", "No such ant."),
        )));
    }

    if dao
        .ants
        .is_favorite_ant(&user.user_id, &req.ant_id)
        .await?
        .is_some()
    {
        dao.ants.unfavorite_ant(&user.user_id, &req.ant_id).await?;
    };

    Ok(AntOnTheWebResponse::UnfavoriteAntResponse)
}

// #[derive(Debug, Serialize, Deserialize)]
// #[serde(rename_all = "camelCase")]
// struct TweetData {
//     pub ant_id: Uuid,
// }
// async fn tweet(State(dao): DaoState, Json(tweet_data): Json<TweetData>) -> impl IntoResponse {
//     let mut ants = dao.ants.write().await;
//     let ant_id = AntId(tweet_data.ant_id);
//     match ants.get_one_by_id(&ant_id).await {
//         None => {
//             return (
//                 StatusCode::NOT_FOUND,
//                 Json(format!("The ant with ID '{}' didn't exist!", ant_id)).into_response(),
//             )
//         }
//         Some(_) => (),
//     }

//     return match ants.add_ant_tweet(ant_id).await {
//         None => (
//             StatusCode::INTERNAL_SERVER_ERROR,
//             Json(format!("Failed to tweet ant with ID '{}'", ant_id)).into_response(),
//         ),
//         Some(ant) => (StatusCode::OK, Json(ant).into_response()),
//     };
// }

pub fn routes() -> ApiRoutes {
    Routes::new()
        .get("/latest-ants", get(latest_ants))
        .get("/unreleased-ants", get(unreleased_ants))
        .get("/released-ants", get(released_ants))
        .get("/declined-ants", get(declined_ants))
        .get("/all-ants", get(all_ants))
        .get("/release", get(get_release))
        .post("/release", post(create_release))
        .get("/latest-release", get(latest_release))
        .get("/total", get(total))
        .post("/suggest", post(make_suggestion))
        .post("/decline", post(decline_ant))
        .post("/favorite", post(favorite_ant))
        .post("/unfavorite", post(unfavorite_ant))
    // .post("/tweet", post(tweet))
}
