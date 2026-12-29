use std::any::Any;

use crate::{
    fixture::{FixtureOptions, TestFixture},
    fixture_github::{bundle, TestGithubStats, OWNER},
};
use ant_on_the_web::github::GitHubStatsBundle;
use chrono::Duration;
use http::{header, StatusCode};
use tracing_test::traced_test;

fn github(fixture: &TestFixture) -> &TestGithubStats {
    let github = fixture.state.github.as_ref() as &dyn Any;
    github.downcast_ref::<TestGithubStats>().unwrap()
}

async fn card(fixture: &TestFixture, username: &str) -> (StatusCode, String) {
    let res = fixture
        .client
        .get(&format!("/api/github/stats?username={username}"))
        .send()
        .await;
    (res.status(), res.text().await)
}

/// A stat as the card writes it.
fn stat(lead: &str, count: &str, noun: &str) -> String {
    format!(r#"{lead} <tspan font-weight="bold">{count}</tspan> {noun}"#)
}

/// `login` with nothing to their name.
fn nobody(login: &str) -> GitHubStatsBundle {
    let mut user = bundle(login);
    user.followers.total_count = 0;
    user.sponsors.total_count = 0;
    user.pull_requests.total_count = 0;
    user.merged_pull_requests.total_count = 0;
    user.issues.total_count = 0;
    user.repositories_contributed_to.total_count = 0;
    user.repositories.total_count = 0;
    user.repositories.nodes.clear();
    user.contributions_collection.total_commit_contributions = 0;
    user.contributions_collection
        .total_pull_request_review_contributions = 0;
    user.contributions_collection
        .contribution_calendar
        .total_contributions = 0;
    user.contributions_collection.contribution_calendar.weeks.clear();
    user
}

/// Stores `user` as if GitHub answered it two hours ago.
async fn store_stale(fixture: &TestFixture, user: &GitHubStatsBundle) {
    fixture
        .state
        .dao
        .github_stats
        .put_stats(
            &user.login.to_lowercase(),
            &serde_json::to_value(user).unwrap(),
            fixture.state.clock.now() - Duration::hours(2),
        )
        .await
        .unwrap();
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_200_svg_card() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = fixture
        .client
        .get("/api/github/stats?username=kaspar-p")
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CONTENT_TYPE], "image/svg+xml");
    assert_eq!(res.headers()[header::CACHE_CONTROL], "public, max-age=3600");
    let body = res.text().await;
    assert!(body.starts_with("<svg"), "{body}");
    assert!(body.contains(">kaspar-p</text>"), "{body}");
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_200_grade() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let (status, body) = card(&fixture, OWNER).await;

    assert_eq!(status, StatusCode::OK);
    // github-readme-stats' grade for kaspar-p's stats: a percentile of 68.1.
    assert!(
        body.contains(r#"grade <tspan font-weight="bold">B-</tspan>"#),
        "{body}"
    );
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_200_four_stats_furthest_above_typical() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let (status, body) = card(&fixture, OWNER).await;

    assert_eq!(status, StatusCode::OK);
    // 134, 2.6, 1.85 and 0.8 times typical, the four highest of kaspar-p's stats.
    for shown in [
        stat("ant who filed", "3,350", "issues"),
        stat("ant with", "26", "followers"),
        stat("ant who built", "37", "repos"),
        stat("ant who merged", "32", "PRs"),
    ] {
        assert!(body.contains(&shown), "{shown} not in {body}");
    }
    // 0.7 times typical, the fifth.
    assert!(!body.contains("ant who helped"), "{body}");
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_200_zero_stats_only_when_fewer_than_four_above_zero() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let mut user = nobody("newcomer");
    user.followers.total_count = 5;
    user.issues.total_count = 1;
    github(&fixture).set_user(user);

    let (status, body) = card(&fixture, "newcomer").await;

    assert_eq!(status, StatusCode::OK);
    for shown in [
        stat("ant with", "5", "followers"),
        stat("ant who filed", "1", "issue"),
        // The first stats at 0, in the card's order.
        stat("ant who made", "0", "commits"),
        stat("ant who opened", "0", "PRs"),
    ] {
        assert!(body.contains(&shown), "{shown} not in {body}");
    }
    assert!(!body.contains("years"), "{body}");
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_200_released_ant() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let released = fixture.state.released.get().await.unwrap();

    let (status, body) = card(&fixture, OWNER).await;

    assert_eq!(status, StatusCode::OK);
    assert!(!released.ants.is_empty());
    assert!(
        released.ants.iter().any(|ant| {
            let name = ant
                .ant_name
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
                .replace('\'', "&apos;");
            body.contains(&format!(
                r#"a random ant: <tspan font-weight="bold">{name}</tspan>"#
            ))
        }),
        "{body}"
    );
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_200_stored_stats_within_an_hour() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let (_, first) = card(&fixture, OWNER).await;
    let mut changed = bundle(OWNER);
    changed.followers.total_count = 555_555;
    github(&fixture).set_user(changed);

    let (status, body) = card(&fixture, OWNER).await;

    assert_eq!(status, StatusCode::OK);
    assert!(first.contains(&stat("ant with", "26", "followers")));
    assert!(body.contains(&stat("ant with", "26", "followers")), "{body}");
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_200_fresh_stats_after_an_hour() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let mut old = bundle(OWNER);
    old.followers.total_count = 777_777;
    store_stale(&fixture, &old).await;

    let (status, body) = card(&fixture, OWNER).await;

    assert_eq!(status, StatusCode::OK);
    assert!(body.contains(&stat("ant with", "26", "followers")), "{body}");
    assert!(!body.contains("777,777"), "{body}");
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_200_stored_stats_when_github_is_down() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let mut old = bundle(OWNER);
    old.followers.total_count = 777_777;
    store_stale(&fixture, &old).await;
    github(&fixture).set_down(true);

    let (status, body) = card(&fixture, OWNER).await;

    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains(&stat("ant with", "777,777", "followers")),
        "{body}"
    );
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_503_github_is_down_for_new_user() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    github(&fixture).set_down(true);

    let (status, _) = card(&fixture, OWNER).await;

    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_404_unknown_user() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = fixture
        .client
        .get("/api/github/stats?username=other")
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_404_not_a_github_login() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let (status, _) = card(&fixture, "not_a_login").await;

    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_200_private_view_only_for_its_owner() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let mut owner = bundle(OWNER);
    owner.followers.total_count = 999_999;
    github(&fixture).set_private_view(owner);
    github(&fixture).set_user(bundle("someone"));
    let mut someone = bundle("someone");
    someone.followers.total_count = 888_888;
    github(&fixture).set_private_view(someone);

    let (_, owners) = card(&fixture, OWNER).await;
    let (_, someones) = card(&fixture, "someone").await;

    assert!(
        owners.contains(&stat("ant with", "999,999", "followers")),
        "{owners}"
    );
    assert!(
        someones.contains(&stat("ant with", "26", "followers")),
        "{someones}"
    );
    assert!(!someones.contains("888,888"), "{someones}");
}

#[tokio::test]
#[traced_test]
async fn github_stats_returns_200_same_stats_for_any_case() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let (_, lower) = card(&fixture, "kaspar-p").await;
    github(&fixture).set_down(true);

    let (status, upper) = card(&fixture, "KASPAR-P").await;

    assert_eq!(status, StatusCode::OK);
    assert!(lower.contains(&stat("ant with", "26", "followers")));
    assert!(upper.contains(&stat("ant with", "26", "followers")), "{upper}");
}
