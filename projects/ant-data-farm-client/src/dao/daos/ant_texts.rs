use super::ants::{insert_unreleased_ant, AntId};
use super::users::UserId;
use ant_library::db::ConnectionPool;
use chrono::{DateTime, TimeDelta, Utc};
use std::sync::Arc;

/// Texts someone sent suggesting an ant, one per message Twilio delivered.
pub struct AntTextsDao {
    database: Arc<ConnectionPool>,
}

/// What became of a text.
#[derive(Debug, PartialEq, Eq)]
pub enum AntText {
    /// The number texted too soon after its last text.
    Throttled,
    /// The text, received now or delivered before, and the ant it became, if it was one.
    Received(Option<AntId>),
}

/// The least time between two of one number's texts.
const THROTTLE_SECONDS: i64 = 2;

impl AntTextsDao {
    pub async fn new(db: Arc<ConnectionPool>) -> Result<AntTextsDao, anyhow::Error> {
        Ok(AntTextsDao { database: db })
    }

    /// Receives text `message_sid` from `phone_number` at `at`, adding `suggestion`, its content and
    /// who suggested it, as an ant unless the message was received before or the number is
    /// throttled.
    pub async fn receive(
        &self,
        message_sid: &str,
        phone_number: &str,
        at: DateTime<Utc>,
        suggestion: Option<(&str, &UserId)>,
    ) -> Result<AntText, anyhow::Error> {
        let mut con = self.database.get().await?;
        let tx = con.transaction().await?;

        // Two texts from one number at once would both see the other not yet saved.
        tx.execute(
            "select pg_advisory_xact_lock(hashtext($1))",
            &[&phone_number],
        )
        .await?;

        if let Some(row) = tx
            .query_opt(
                "select ant_id from ant_text where message_sid = $1",
                &[&message_sid],
            )
            .await?
        {
            let ant_id: Option<uuid::Uuid> = row.get("ant_id");
            return Ok(AntText::Received(ant_id.map(AntId)));
        }

        let throttled: bool = tx
            .query_one(
                "
            select exists (
                select 1 from ant_text
                where phone_number = $1 and received_at > $2
            ) as throttled",
                &[&phone_number, &(at - TimeDelta::seconds(THROTTLE_SECONDS))],
            )
            .await?
            .get("throttled");
        if throttled {
            return Ok(AntText::Throttled);
        }

        let ant_id = match suggestion {
            None => None,
            Some((content, user_id)) => {
                let ant_id = AntId(uuid::Uuid::new_v4());
                insert_unreleased_ant(&tx, &ant_id, content, user_id).await?;
                Some(ant_id)
            }
        };
        tx.execute(
            "
        insert into ant_text
            (message_sid, phone_number, received_at, ant_id)
        values
            ($1, $2, $3, $4)",
            &[&message_sid, &phone_number, &at, &ant_id.map(|id| id.0)],
        )
        .await?;
        tx.commit().await?;

        Ok(AntText::Received(ant_id))
    }
}
