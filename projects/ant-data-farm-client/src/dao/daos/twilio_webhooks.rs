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

    /// Whether text `message_sid` is the first `phone_number` sent us: no other saved webhook is a
    /// text from it. Delivery statuses have no body, and the same message delivered again is
    /// still the first.
    pub async fn is_first_text(
        &self,
        phone_number: &str,
        message_sid: &str,
    ) -> Result<bool, anyhow::Error> {
        let row = self
            .database
            .get()
            .await?
            .query_one(
                "
            select not exists (
                select 1 from twilio_webhook
                where
                    payload->>'From' = $1 and
                    payload ? 'Body' and
                    payload->>'MessageSid' <> $2
            ) as first",
                &[&phone_number, &message_sid],
            )
            .await?;

        Ok(row.get("first"))
    }
}
