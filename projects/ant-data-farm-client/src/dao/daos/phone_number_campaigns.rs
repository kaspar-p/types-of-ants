use ant_library::db::ConnectionPool;
use chrono::{DateTime, Utc};
use std::sync::Arc;

/// What each number that texted us has been sent, a column per campaign.
pub struct PhoneNumberCampaignsDao {
    database: Arc<ConnectionPool>,
}

impl PhoneNumberCampaignsDao {
    pub async fn new(db: Arc<ConnectionPool>) -> Result<PhoneNumberCampaignsDao, anyhow::Error> {
        Ok(PhoneNumberCampaignsDao { database: db })
    }

    /// Records `phone_number` welcomed at `at`, unless it already was, and returns whether this
    /// was its welcome. One statement, so two texts at once can't both be.
    pub async fn welcome(
        &self,
        phone_number: &str,
        at: DateTime<Utc>,
    ) -> Result<bool, anyhow::Error> {
        let welcomed = self
            .database
            .get()
            .await?
            .query_opt(
                "
            insert into phone_number_campaign
                (phone_number, welcome_message_received_at)
            values
                ($1, $2)
            on conflict (phone_number) do update
                set welcome_message_received_at = excluded.welcome_message_received_at
                where phone_number_campaign.welcome_message_received_at is null
            returning phone_number",
                &[&phone_number, &at],
            )
            .await?;

        Ok(welcomed.is_some())
    }
}
