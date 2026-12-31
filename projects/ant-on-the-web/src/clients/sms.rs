use std::any::Any;

use ant_library::secret::{format::Text, load_secret};
use serde::Deserialize;
use tracing::{debug, error, info};

/// The body of a text typesofants sends, from `message`. Every text starts with the site's name,
/// so whoever reads it knows who it's from, as carriers ask.
pub fn text(message: &str) -> String {
    format!("typesofants.org: {message}")
}

#[async_trait::async_trait]
pub trait SmsSender: Any + Send + Sync {
    /// Send an SMS message to `to_phone` with the `content` as body. Return a unique identifier
    /// for the message if there is one, likely from the sms provider.
    async fn send_msg(&self, to_phone: &str, content: &str) -> Result<String, SmsError>;
}

/// Sends texts through Twilio's Messages API.
pub struct Sms {
    /// Twilio's API, like https://api.twilio.com, or a stand-in for it in tests.
    twilio_url: String,
    account_id: String,
    /// A restricted API key that can only send messages, so sending never uses the account's auth
    /// token, which can do anything to the account. Only checking Twilio's webhooks needs that.
    api_key_sid: String,
    api_key_secret: String,
    source_phone: String,

    client: reqwest::Client,
}

pub enum SmsError {
    InternalServerError(anyhow::Error),
    BadPhoneNumber,
}

/// The part of Twilio's message resource we keep.
#[derive(Deserialize)]
struct TwilioMessage {
    sid: String,
}

impl Sms {
    pub fn new(twilio_url: &str) -> Self {
        Sms {
            twilio_url: twilio_url.to_string(),
            account_id: load_secret("twilio_account_id")
                .unwrap()
                .parse::<Text>()
                .unwrap()
                .0,
            api_key_sid: load_secret("twilio_sms_messages_api_key_sid")
                .unwrap()
                .parse::<Text>()
                .unwrap()
                .0,
            api_key_secret: load_secret("twilio_sms_messages_api_key")
                .unwrap()
                .parse::<Text>()
                .unwrap()
                .0,
            source_phone: load_secret("twilio_phone_number")
                .unwrap()
                .parse::<Text>()
                .unwrap()
                .0,
            client: reqwest::Client::new(),
        }
    }

    async fn post_message(&self, to_phone: &str, content: &str) -> Result<String, SmsError> {
        let url = format!(
            "{}/2010-04-01/Accounts/{}/Messages.json",
            self.twilio_url, self.account_id
        );

        let res = self
            .client
            .post(url)
            .basic_auth(&self.api_key_sid, Some(&self.api_key_secret))
            .form(&[
                ("To", to_phone),
                ("From", self.source_phone.as_str()),
                ("Body", content),
            ])
            .send()
            .await
            .map_err(|e| SmsError::InternalServerError(anyhow::anyhow!(e)))?;

        let status = res.status();
        let body = res
            .text()
            .await
            .map_err(|e| SmsError::InternalServerError(anyhow::anyhow!(e)))?;

        // Twilio answers 400 for a number that can't receive texts.
        if status == reqwest::StatusCode::BAD_REQUEST {
            info!("sending sms to that number failed: {body}");
            return Err(SmsError::BadPhoneNumber);
        }

        if !status.is_success() {
            return Err(SmsError::InternalServerError(anyhow::anyhow!(
                "twilio answered {status}: {body}"
            )));
        }

        let msg: TwilioMessage = serde_json::from_str(&body)
            .map_err(|e| SmsError::InternalServerError(anyhow::anyhow!(e)))?;

        Ok(msg.sid)
    }
}

#[async_trait::async_trait]
impl SmsSender for Sms {
    async fn send_msg(&self, to_phone: &str, content: &str) -> Result<String, SmsError> {
        // The content holds a one-time code, so it stays out of the logs.
        debug!("Sending SMS to {to_phone}");
        let sid = self.post_message(to_phone, content).await;

        if let Err(SmsError::InternalServerError(e)) = &sid {
            error!("ANT-ERR-048: sending sms failed: {e:#}");
        }

        let sid = sid?;
        debug!("Sent SMS {sid}");

        Ok(sid)
    }
}
