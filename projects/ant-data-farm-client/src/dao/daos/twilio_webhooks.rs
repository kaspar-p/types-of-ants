use ant_library::db::ConnectionPool;
use std::sync::Arc;

/// Webhooks Twilio sent, kept as they came.
pub struct TwilioWebhooksDao {
    database: Arc<ConnectionPool>,
}

impl TwilioWebhooksDao {
    pub async fn new(db: Arc<ConnectionPool>) -> Result<TwilioWebhooksDao, anyhow::Error> {
        Ok(TwilioWebhooksDao { database: db })
    }

    /// Saves one webhook's form fields, as a JSON object of each field's name to its value.
    pub async fn save(&self, payload: &serde_json::Value) -> Result<(), anyhow::Error> {
        self.database
            .get()
            .await?
            .execute(
                "insert into twilio_webhook (payload) values ($1)",
                &[payload],
            )
            .await?;

        Ok(())
    }
}
