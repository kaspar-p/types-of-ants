use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

use ant_on_the_web::github::{GitHubError, GitHubStats, GitHubStatsBundle};

/// Who owns the private token, as the stand-in tells it.
pub const OWNER: &str = "kaspar-p";

/// A user as GitHub answered, kaspar-p's real answer under `login`.
pub fn bundle(login: &str) -> GitHubStatsBundle {
    let answer: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string("./tests/integration/test-static/github_stats.ok.json").unwrap(),
    )
    .unwrap();
    let mut user: GitHubStatsBundle =
        serde_json::from_value(answer.pointer("/data/user").unwrap().clone()).unwrap();
    user.login = login.to_string();
    user
}

/// A stand-in for GitHub: the users it knows, as each token sees them, and whether it answers.
pub struct TestGithubStats {
    public: Mutex<HashMap<String, GitHubStatsBundle>>,
    private: Mutex<HashMap<String, GitHubStatsBundle>>,
    down: AtomicBool,
}

impl TestGithubStats {
    /// Knows only OWNER, the same to either token.
    pub fn new() -> Self {
        let stand_in = TestGithubStats {
            public: Mutex::new(HashMap::new()),
            private: Mutex::new(HashMap::new()),
            down: AtomicBool::new(false),
        };
        stand_in.set_user(bundle(OWNER));
        stand_in.set_private_view(bundle(OWNER));
        stand_in
    }

    /// What the public token sees of a user, from now on.
    pub fn set_user(&self, user: GitHubStatsBundle) {
        self.public
            .lock()
            .unwrap()
            .insert(user.login.to_lowercase(), user);
    }

    /// What the private token sees of a user, from now on.
    pub fn set_private_view(&self, user: GitHubStatsBundle) {
        self.private
            .lock()
            .unwrap()
            .insert(user.login.to_lowercase(), user);
    }

    /// Whether GitHub answers nothing but rate limits.
    pub fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl GitHubStats for TestGithubStats {
    async fn private_token_owner(&self) -> Result<String, GitHubError> {
        match self.down.load(Ordering::SeqCst) {
            true => Err(GitHubError::RateLimited),
            false => Ok(OWNER.to_string()),
        }
    }

    async fn get_stats(
        &self,
        username: &str,
        use_private_token: bool,
    ) -> Result<GitHubStatsBundle, GitHubError> {
        if self.down.load(Ordering::SeqCst) {
            return Err(GitHubError::RateLimited);
        }
        let users = match use_private_token {
            true => &self.private,
            false => &self.public,
        };
        users
            .lock()
            .unwrap()
            .get(&username.to_lowercase())
            .cloned()
            .ok_or(GitHubError::UserNotFound)
    }
}
