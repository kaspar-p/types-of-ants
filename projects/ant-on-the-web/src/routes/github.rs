use std::sync::LazyLock;

use ant_library::routes::Routes;
use axum::{
    extract::{Query, State},
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::Duration;
use http::{header, StatusCode};
use serde::Deserialize;
use tracing::error;

use crate::{
    err::AntOnTheWebError,
    github::{GitHubError, GitHubStatsBundle},
    routes::lib::github_card,
    state::{ApiRoutes, InnerApiState},
};

/// How long stored stats are shown before GitHub is asked again. A card costs GitHub one query an
/// hour, however often it's viewed.
const FRESH_FOR: Duration = Duration::hours(1);

/// What GitHub allows a login to be, so nothing else is asked for or stored.
static LOGIN: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9-]{0,38}$").unwrap());

#[derive(Deserialize)]
pub struct GitHubUsernameParams {
    username: String,
}

fn internal(id: &'static str, err: anyhow::Error) -> AntOnTheWebError {
    AntOnTheWebError::InternalServerError { id, err: Some(err) }
}

/// Asks GitHub for `username`'s stats, with the private token only for its owner. If GitHub
/// can't say who that is, everyone gets the public token, which never shows private activity.
async fn fetch(state: &InnerApiState, username: &str) -> Result<GitHubStatsBundle, GitHubError> {
    let use_private_token = match state.github.private_token_owner().await {
        Ok(owner) => owner.eq_ignore_ascii_case(username),
        Err(e) => {
            error!("ANT-ERR-201: who owns the private GitHub token: {e:?}");
            false
        }
    };
    state.github.get_stats(username, use_private_token).await
}

/// A released ant's name, picked at random, or none before the first release.
async fn random_ant(state: &InnerApiState) -> Result<Option<String>, AntOnTheWebError> {
    let released = state
        .released
        .get()
        .await
        .map_err(|e| internal("ANT-ERR-202", e))?;
    if released.ants.is_empty() {
        return Ok(None);
    }
    let mut buf = [0u8; 4];
    state.rng.fill(&mut buf);
    let i = u32::from_le_bytes(buf) as usize % released.ants.len();
    Ok(Some(released.ants[i].ant_name.clone()))
}

/// `username`'s card, from stored stats less than FRESH_FOR old, else from GitHub. While GitHub is
/// down, stored stats of any age are shown; a user with none gets 503.
async fn get_github_stats(
    State(state): State<InnerApiState>,
    Query(q): Query<GitHubUsernameParams>,
) -> Result<Response, AntOnTheWebError> {
    if !LOGIN.is_match(&q.username) {
        return Err(AntOnTheWebError::NoSuchResource);
    }
    // GitHub logins ignore case, so one user is one row.
    let key = q.username.to_lowercase();
    let now = state.clock.now();

    let stored = state
        .dao
        .github_stats
        .get_stats(&key)
        .await
        .map_err(|e| internal("ANT-ERR-203", e))?
        // Stored by an older query whose shape no longer reads counts as none.
        .and_then(|(stats, at)| {
            Some((serde_json::from_value::<GitHubStatsBundle>(stats).ok()?, at))
        });

    let stats = match stored {
        Some((stats, at)) if now - at < FRESH_FOR => stats,
        stored => match fetch(&state, &q.username).await {
            Ok(stats) => {
                let json =
                    serde_json::to_value(&stats).map_err(|e| internal("ANT-ERR-204", e.into()))?;
                state
                    .dao
                    .github_stats
                    .put_stats(&key, &json, now)
                    .await
                    .map_err(|e| internal("ANT-ERR-205", e))?;
                stats
            }
            Err(GitHubError::UserNotFound) => return Err(AntOnTheWebError::NoSuchResource),
            Err(e) => {
                error!("ANT-ERR-206: GitHub stats for {}: {e:?}", q.username);
                match stored {
                    Some((stats, _)) => stats,
                    None => {
                        return Ok((
                            StatusCode::SERVICE_UNAVAILABLE,
                            "GitHub isn't answering, and there are no stats for this user yet.",
                        )
                            .into_response())
                    }
                }
            }
        },
    };

    let ant = random_ant(&state).await?;
    let svg = github_card::render(&stats, now, ant.as_deref());

    Ok((
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            // Cloudflare and GitHub's image proxy answer most views from this.
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        svg,
    )
        .into_response())
}

pub fn routes() -> ApiRoutes {
    Routes::new().get("/stats", get(get_github_stats))
}
