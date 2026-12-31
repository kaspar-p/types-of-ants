use std::any::Any;

use ant_library::secret::{format::Text, load_secret};
use anyhow::anyhow;
use chrono::{DateTime, Utc};
use http::{header, StatusCode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::sync::OnceCell;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubStatsCount {
    pub total_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubStatsContributionsCollection {
    pub total_commit_contributions: i64,
    pub total_pull_request_review_contributions: i64,
    pub contribution_calendar: GitHubStatsContributionCalendar,
}

/// The last year of contributions, a week at a time.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubStatsContributionCalendar {
    pub total_contributions: i64,
    pub weeks: Vec<GitHubStatsContributionsCollectionWeek>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubStatsContributionsCollectionWeek {
    pub contribution_days: Vec<GitHubStatsContributionsCollectionDay>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubStatsContributionsCollectionDay {
    pub contribution_count: i64,
}

/// The user's own repositories, forks left out, the 100 with the most stars.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubStatsRepositories {
    pub total_count: i64,
    pub nodes: Vec<GitHubStatsRepository>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubStatsRepository {
    pub stargazer_count: i64,
    pub fork_count: i64,
}

/// A user, as QUERY asks for them. Stored as it came, so a stat added to the card needs no
/// refetch when the query already has it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubStatsBundle {
    pub login: String,
    pub created_at: DateTime<Utc>,
    pub followers: GitHubStatsCount,
    pub sponsors: GitHubStatsCount,
    pub pull_requests: GitHubStatsCount,
    pub merged_pull_requests: GitHubStatsCount,
    pub issues: GitHubStatsCount,
    pub repositories_contributed_to: GitHubStatsCount,
    pub repositories: GitHubStatsRepositories,
    pub contributions_collection: GitHubStatsContributionsCollection,
}

#[derive(Debug, Deserialize)]
struct GraphQLError {
    #[serde(rename = "type")]
    error_type: Option<String>,
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GraphQLResponse<T> {
    data: Option<T>,
    errors: Option<Vec<GraphQLError>>,
}

#[derive(Debug, Deserialize)]
struct GraphQLUser {
    user: Option<GitHubStatsBundle>,
}

#[derive(Debug, Deserialize)]
struct GraphQLViewer {
    viewer: GraphQLLogin,
}

#[derive(Debug, Deserialize)]
struct GraphQLLogin {
    login: String,
}

#[derive(Debug)]
pub enum GitHubError {
    InternalServerError(anyhow::Error),
    UserNotFound,
    RateLimited,
}

#[async_trait::async_trait]
pub trait GitHubStats: Any + Send + Sync {
    /// Whose private contributions the private token can see. Only their own card may use it: GitHub
    /// counts anyone's contributions as the token's owner sees them, so anyone else's card would
    /// show their activity in the owner's private repositories.
    async fn private_token_owner(&self) -> Result<String, GitHubError>;

    async fn get_stats(
        &self,
        username: &str,
        use_private_token: bool,
    ) -> Result<GitHubStatsBundle, GitHubError>;
}

pub struct GitHub {
    github_url: String,
    /// An API token that allows broad/private access, to be used by specific users.
    private_api_token: String,
    /// An API token that allows narrow/public access, to be used by everyone
    public_api_token: String,
    /// The private token's owner, asked once.
    owner: OnceCell<String>,

    client: reqwest::Client,
}

const QUERY: &str = "
        query($login: String!) {
          user(login: $login) {
            login
            createdAt
            followers { totalCount }
            sponsors { totalCount }
            pullRequests { totalCount }
            mergedPullRequests: pullRequests(states: MERGED) { totalCount }
            issues { totalCount }
            repositoriesContributedTo(contributionTypes: [COMMIT, ISSUE, PULL_REQUEST, REPOSITORY]) { totalCount }
            repositories(ownerAffiliations: OWNER, isFork: false, first: 100,
                        orderBy: {field: STARGAZERS, direction: DESC}) {
              totalCount
              nodes { stargazerCount forkCount }
            }
            contributionsCollection {
              totalCommitContributions
              totalPullRequestReviewContributions
              contributionCalendar {
                totalContributions
                weeks { contributionDays { contributionCount } }
              }
            }
          }
        }";

const VIEWER_QUERY: &str = "query { viewer { login } }";

const GITHUB_URL: &str = "https://api.github.com";

fn text_secret(name: &str) -> String {
    load_secret(name)
        .unwrap_or_else(|e| panic!("load secret {name}: {}", ant_library::errors::chain(&e)))
        .parse::<Text>()
        .unwrap()
        .0
}

impl GitHub {
    /// GitHub's GraphQL API.
    pub fn new() -> Self {
        Self::at(GITHUB_URL)
    }

    /// A stand-in for GitHub's API at `github_url`, for tests.
    pub fn at(github_url: &str) -> Self {
        GitHub {
            github_url: github_url.to_string(),
            private_api_token: text_secret("gh_card_api_token_broad"),
            public_api_token: text_secret("gh_card_api_token"),
            owner: OnceCell::new(),
            client: reqwest::Client::new(),
        }
    }

    async fn query<T: DeserializeOwned>(
        &self,
        token: &str,
        query: &str,
        variables: serde_json::Value,
    ) -> Result<T, GitHubError> {
        let res = self
            .client
            .post(format!("{}/graphql", self.github_url))
            .header(header::USER_AGENT, "ant-on-the-web :: typesofants.org")
            .header(header::CONTENT_TYPE, "application/json")
            .bearer_auth(token)
            .json(&serde_json::json!({ "query": query, "variables": variables }))
            .send()
            .await
            .map_err(|e| GitHubError::InternalServerError(e.into()))?;

        // GitHub answers an exhausted rate limit with either, a secondary limit with 403.
        if matches!(
            res.status(),
            StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN
        ) {
            return Err(GitHubError::RateLimited);
        }

        let body = res
            .error_for_status()
            .map_err(|e| GitHubError::InternalServerError(e.into()))?
            .json::<GraphQLResponse<T>>()
            .await
            .map_err(|e| GitHubError::InternalServerError(e.into()))?;

        if let Some(err) = body.errors.as_ref().and_then(|errs| errs.first()) {
            return Err(match err.error_type.as_deref() {
                Some("NOT_FOUND") => GitHubError::UserNotFound,
                Some("RATE_LIMITED") => GitHubError::RateLimited,
                _ => GitHubError::InternalServerError(anyhow!(
                    "GitHub answered {:?}: {}",
                    err.error_type,
                    err.message.as_deref().unwrap_or_default()
                )),
            });
        }

        body.data.ok_or_else(|| {
            GitHubError::InternalServerError(anyhow!("GitHub answered no data and no error"))
        })
    }
}

#[async_trait::async_trait]
impl GitHubStats for GitHub {
    async fn private_token_owner(&self) -> Result<String, GitHubError> {
        self.owner
            .get_or_try_init(|| async {
                let viewer: GraphQLViewer = self
                    .query(&self.private_api_token, VIEWER_QUERY, serde_json::json!({}))
                    .await?;
                Ok(viewer.viewer.login)
            })
            .await
            .cloned()
    }

    async fn get_stats(
        &self,
        username: &str,
        use_private_token: bool,
    ) -> Result<GitHubStatsBundle, GitHubError> {
        let token = match use_private_token {
            true => &self.private_api_token,
            false => &self.public_api_token,
        };

        let user: GraphQLUser = self
            .query(token, QUERY, serde_json::json!({ "login": username }))
            .await?;

        user.user.ok_or(GitHubError::UserNotFound)
    }
}
