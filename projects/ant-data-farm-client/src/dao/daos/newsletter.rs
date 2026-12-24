use ant_library::db::ConnectionPool;
use std::sync::Arc;

/// The newsletter's addresses, which belong to no account.
pub struct NewsletterDao {
    database: Arc<ConnectionPool>,
}

impl NewsletterDao {
    pub async fn new(db: Arc<ConnectionPool>) -> Result<NewsletterDao, anyhow::Error> {
        Ok(NewsletterDao { database: db })
    }

    /// Subscribes an address. False if it already was.
    pub async fn subscribe(&self, email: &str) -> Result<bool, anyhow::Error> {
        let added = self
            .database
            .get()
            .await?
            .execute(
                "insert into newsletter_subscription (email) values ($1) on conflict do nothing",
                &[&email],
            )
            .await?;

        Ok(added == 1)
    }
}
