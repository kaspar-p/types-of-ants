use std::any::Any;

use ant_library::secret::{format::Text, load_secret};
use serde::{Deserialize, Serialize};
use tracing::{debug, error, info};

pub enum EmailError {
    InternalServerError(anyhow::Error),
}

#[async_trait::async_trait]
pub trait EmailSender: Any + Send + Sync {
    /// Send a single email to `recipient_email` with the subject and content as desired.
    async fn send_email(
        &self,
        recipient_email: &str,
        subject: String,
        content: String,
    ) -> Result<String, EmailError>;
}

/// Sends emails through Mailjet's Send API v3.
pub struct MailjetEmailSender {
    /// Mailjet's API, like https://api.mailjet.com, or a stand-in for it in tests.
    mailjet_url: String,
    api_key: String,
    secret_key: String,
    from_email: String,
    from_name: String,

    client: reqwest::Client,
}

/// A message as Mailjet's Send API v3 takes one.
#[derive(Serialize)]
struct MailjetMessage<'a> {
    #[serde(rename = "FromEmail")]
    from_email: &'a str,
    #[serde(rename = "FromName")]
    from_name: &'a str,
    #[serde(rename = "Subject")]
    subject: &'a str,
    #[serde(rename = "Text-part")]
    text: &'a str,
    #[serde(rename = "Recipients")]
    recipients: [MailjetRecipient<'a>; 1],
}

#[derive(Serialize)]
struct MailjetRecipient<'a> {
    #[serde(rename = "Email")]
    email: &'a str,
}

/// The part of Mailjet's answer we keep: each message it sent.
#[derive(Deserialize)]
struct MailjetSent {
    #[serde(rename = "Sent")]
    sent: Vec<MailjetSentMessage>,
}

#[derive(Deserialize)]
struct MailjetSentMessage {
    #[serde(rename = "MessageUUID")]
    message_uuid: String,
}

impl MailjetEmailSender {
    pub fn new(mailjet_url: &str) -> Self {
        Self {
            mailjet_url: mailjet_url.to_string(),
            api_key: load_secret("mailjet_api_key")
                .unwrap()
                .parse::<Text>()
                .unwrap()
                .0,
            secret_key: load_secret("mailjet_secret_key")
                .unwrap()
                .parse::<Text>()
                .unwrap()
                .0,
            from_email: dotenv::var("ANT_ON_THE_WEB_MAILJET_SENDER_EMAIL")
                .expect("No ANT_ON_THE_WEB_MAILJET_SENDER_EMAIL."),
            from_name: dotenv::var("ANT_ON_THE_WEB_MAILJET_SENDER_FROM")
                .expect("No ANT_ON_THE_WEB_MAILJET_SENDER_FROM."),
            client: reqwest::Client::new(),
        }
    }

    async fn post_message(
        &self,
        recipient_email: &str,
        subject: &str,
        content: &str,
    ) -> Result<String, anyhow::Error> {
        let message = MailjetMessage {
            from_email: &self.from_email,
            from_name: &self.from_name,
            subject,
            text: content,
            recipients: [MailjetRecipient {
                email: recipient_email,
            }],
        };

        let res = self
            .client
            .post(format!("{}/v3/send", self.mailjet_url))
            .basic_auth(&self.api_key, Some(&self.secret_key))
            .json(&message)
            .send()
            .await?;

        let status = res.status();
        let body = res.text().await?;
        if !status.is_success() {
            anyhow::bail!("mailjet answered {status}: {body}");
        }

        let sent: MailjetSent = serde_json::from_str(&body)?;
        match sent.sent.into_iter().next() {
            Some(message) => Ok(message.message_uuid),
            None => anyhow::bail!("mailjet sent nothing: {body}"),
        }
    }
}

#[async_trait::async_trait]
impl EmailSender for MailjetEmailSender {
    async fn send_email(
        &self,
        recipient_email: &str,
        subject: String,
        content: String,
    ) -> Result<String, EmailError> {
        // The content can hold a one-time code, so it stays out of the logs.
        debug!("Sending email to {recipient_email}");
        let id = self
            .post_message(recipient_email, &subject, &content)
            .await
            .map_err(|e| {
                error!("ANT-ERR-047: sending email failed: {e:#}");
                EmailError::InternalServerError(e)
            })?;
        info!("Sent email {id}");

        Ok(id)
    }
}
