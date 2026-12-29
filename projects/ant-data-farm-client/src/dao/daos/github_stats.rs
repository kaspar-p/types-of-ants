use ant_library::db::ConnectionPool;
use chrono::{DateTime, Utc};
use std::sync::Arc;

/// GitHub users' stats as GitHub last answered them, so a card needs GitHub at most once an hour,
/// and still renders while GitHub is down.
pub struct GitHubStatsDao {
    database: Arc<ConnectionPool>,
}

impl GitHubStatsDao {
    pub async fn new(db: Arc<ConnectionPool>) -> Result<Self, anyhow::Error> {
        Ok(Self { database: db })
    }

    /// The stats stored for `username`, and when GitHub answered them.
    pub async fn get_stats(
        &self,
        username: &str,
    ) -> Result<Option<(serde_json::Value, DateTime<Utc>)>, anyhow::Error> {
        let stats = self
            .database
            .get()
            .await?
            .query_opt(
                "
            select stats, fetched_at
            from github_stats
            where username = $1
            ",
                &[&username],
            )
            .await?
            .map(|r| (r.get("stats"), r.get("fetched_at")));

        Ok(stats)
    }

    /// Stores `stats` for `username`, replacing what was.
    pub async fn put_stats(
        &self,
        username: &str,
        stats: &serde_json::Value,
        fetched_at: DateTime<Utc>,
    ) -> Result<(), anyhow::Error> {
        self.database
            .get()
            .await?
            .execute(
                "
            insert into github_stats (username, stats, fetched_at)
            values ($1, $2, $3)
            on conflict (username) do update
            set stats = excluded.stats, fetched_at = excluded.fetched_at
            ",
                &[&username, stats, &fetched_at],
            )
            .await?;

        Ok(())
    }
}
