use std::env::set_var;

use ant_on_the_web::github::{GitHub, GitHubError, GitHubStats};
use axum::{
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use http::StatusCode;
use serde_json::{json, Value};
use tokio::net::TcpListener;

/// As tests/integration/test-secrets has them.
const PUBLIC_TOKEN: &str = "gh-public-test-token";
const PRIVATE_TOKEN: &str = "gh-broad-test-token";

fn answer(file: &str) -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(format!("./tests/integration/test-static/{file}")).unwrap(),
    )
    .unwrap()
}

/// GitHub's GraphQL API as each token sees it: the private token owns kaspar-p, and sees 1000
/// more followers than the public one does.
async fn graphql(headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let token = headers["authorization"]
        .to_str()
        .unwrap()
        .trim_start_matches("Bearer ")
        .to_string();
    let query = body["query"].as_str().unwrap();

    if query.contains("viewer") {
        return match token.as_str() {
            PRIVATE_TOKEN => Json(json!({ "data": { "viewer": { "login": "kaspar-p" } } })),
            _ => Json(json!({ "data": { "viewer": { "login": "someone-else" } } })),
        }
        .into_response();
    }

    match body["variables"]["login"].as_str().unwrap() {
        "rate-limited" => StatusCode::TOO_MANY_REQUESTS.into_response(),
        "kaspar-p" => {
            let mut ok = answer("github_stats.ok.json");
            if token == PRIVATE_TOKEN {
                ok["data"]["user"]["followers"]["totalCount"] = json!(1026);
            }
            Json(ok).into_response()
        }
        _ => Json(answer("github_stats.err.json")).into_response(),
    }
}

/// The real client, at a stand-in for GitHub's API.
async fn github() -> GitHub {
    let app = Router::new().route("/graphql", post(graphql));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    unsafe { set_var("TYPESOFANTS_SECRET_DIR", "./tests/integration/test-secrets") };
    GitHub::at(&format!("http://{addr}"))
}

#[tokio::test]
async fn github_graphql_returns_200_user_stats() {
    let github = github().await;

    let user = github.get_stats("kaspar-p", false).await.unwrap();

    assert_eq!(user.login, "kaspar-p");
    assert_eq!(user.followers.total_count, 26);
    assert_eq!(user.issues.total_count, 3350);
    assert_eq!(user.repositories.total_count, 37);
    assert_eq!(
        user.contributions_collection
            .contribution_calendar
            .total_contributions,
        172
    );
}

#[tokio::test]
async fn github_graphql_returns_200_not_found_unknown_user() {
    let github = github().await;

    let err = github.get_stats("nobody-at-all", false).await.unwrap_err();

    assert!(matches!(err, GitHubError::UserNotFound), "{err:?}");
}

#[tokio::test]
async fn github_graphql_returns_429_rate_limited() {
    let github = github().await;

    let err = github.get_stats("rate-limited", false).await.unwrap_err();

    assert!(matches!(err, GitHubError::RateLimited), "{err:?}");
}

#[tokio::test]
async fn github_graphql_returns_200_private_token_owner() {
    let github = github().await;

    assert_eq!(github.private_token_owner().await.unwrap(), "kaspar-p");
}

#[tokio::test]
async fn github_graphql_returns_200_private_view_with_private_token() {
    let github = github().await;

    let private = github.get_stats("kaspar-p", true).await.unwrap();
    let public = github.get_stats("kaspar-p", false).await.unwrap();

    assert_eq!(private.followers.total_count, 1026);
    assert_eq!(public.followers.total_count, 26);
}
