use anyhow::Context;
use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::Value;

use ant_zookeeper::secrets::SecretId;

use super::{
    window::{Range, Window},
    zookeeper_secrets,
};

/// Twilio, which sends typesofants' texts, read with the account's auth token from prod's
/// secrets: its message log, where it sends webhooks, the 10DLC campaign and the API keys. It
/// changes nothing.
#[derive(clap::Args)]
pub struct TwilioCmd {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Every text sent or received, oldest first: when, which way, its status and error code,
    /// from, to and its body. Texts Twilio answers itself, like HELP, show here and nowhere else.
    Messages {
        #[command(flatten)]
        window: Window,
    },
    /// Where Twilio sends what it hears: each messaging service's incoming-message webhook and
    /// status callback, each number's own, and Conversations' account webhook.
    Webhooks,
    /// Each messaging service's 10DLC campaign: its status, why it was refused, and its HELP,
    /// opt-out and opt-in replies and keywords.
    Campaign,
    /// The account's API keys and what each may do.
    Keys,
}

/// The texts read when neither --since nor --from is given, like the logs read.
const DEFAULT_SINCE: TimeDelta = TimeDelta::hours(1);

pub async fn twilio(cmd: TwilioCmd) -> Result<(), anyhow::Error> {
    let twilio = Twilio::prod()?;
    let lines = match cmd.action {
        Action::Messages { window } => {
            let range = window
                .range(Utc::now(), Some(DEFAULT_SINCE))?
                .expect("a default window");
            render_messages(twilio.messages(range).await?)
        }
        Action::Webhooks => render_webhooks(&twilio.webhooks().await?),
        Action::Campaign => render_campaigns(&twilio.campaigns().await?),
        Action::Keys => render_keys(&twilio.keys().await?),
    };
    for line in lines {
        println!("{line}");
    }
    Ok(())
}

/// The account's id and auth token, which ant-zookeeper keeps with prod's secrets.
const ACCOUNT_ID: SecretId = SecretId {
    environment: "prod",
    name: "twilio_account_id",
    host: None,
};
const AUTH_TOKEN: SecretId = SecretId {
    environment: "prod",
    name: "twilio_auth_token",
    host: None,
};

/// Where each of Twilio's APIs answers. Tests point them all at one stand-in.
struct Hosts {
    api: String,
    messaging: String,
    conversations: String,
    iam: String,
}

impl Hosts {
    fn twilio() -> Self {
        Self {
            api: "https://api.twilio.com".to_string(),
            messaging: "https://messaging.twilio.com".to_string(),
            conversations: "https://conversations.twilio.com".to_string(),
            iam: "https://iam.twilio.com".to_string(),
        }
    }
}

pub(crate) struct Twilio {
    account: String,
    auth_token: String,
    hosts: Hosts,
    client: reqwest::Client,
}

/// A text, as Twilio's message log lists it.
#[derive(Debug, Deserialize)]
struct Message {
    /// RFC 2822, like "Thu, 24 Dec 2026 00:14:35 +0000".
    date_created: String,
    direction: String,
    status: String,
    error_code: Option<i64>,
    from: String,
    to: String,
    body: String,
}

impl Message {
    fn created(&self) -> Result<DateTime<Utc>, anyhow::Error> {
        Ok(DateTime::parse_from_rfc2822(&self.date_created)
            .with_context(|| format!("Twilio's date {:?} isn't RFC 2822", self.date_created))?
            .with_timezone(&Utc))
    }
}

/// Where Twilio sends what it hears, as its APIs list each place.
struct Webhooks {
    services: Vec<Value>,
    numbers: Vec<Value>,
    conversations: Value,
    conversation_addresses: Vec<Value>,
}

/// A messaging service and its 10DLC campaigns.
struct Campaigns {
    service: Value,
    campaigns: Vec<Value>,
}

/// An API key, as the key list names it, with its permissions from IAM.
struct Key {
    listed: Value,
    policy: Value,
}

impl Twilio {
    fn new(hosts: Hosts, account: &str, auth_token: &str) -> Self {
        Self {
            account: account.to_string(),
            auth_token: auth_token.to_string(),
            hosts,
            client: reqwest::Client::new(),
        }
    }

    fn prod() -> Result<Self, anyhow::Error> {
        let secrets = zookeeper_secrets()?;
        let read = |id: SecretId| -> Result<String, anyhow::Error> {
            let value = secrets.read(id)?;
            Ok(String::from_utf8(value)
                .with_context(|| format!("{} isn't text", id.name))?
                .trim()
                .to_string())
        };
        Ok(Self::new(
            Hosts::twilio(),
            &read(ACCOUNT_ID)?,
            &read(AUTH_TOKEN)?,
        ))
    }

    async fn get(&self, url: &str) -> Result<Value, anyhow::Error> {
        let res = self
            .client
            .get(url)
            .basic_auth(&self.account, Some(&self.auth_token))
            .send()
            .await
            .with_context(|| format!("Twilio at {url} unreachable"))?;
        let status = res.status();
        let body = res.text().await?;
        if !status.is_success() {
            anyhow::bail!("Twilio: {status} {body}");
        }
        serde_json::from_str(&body).context("Twilio's answer isn't JSON")
    }

    /// Every item under `key` in a list, page after page. The 2010 API names the next page by its
    /// path, the newer ones by their whole URL.
    async fn list(&self, first: String, key: &str) -> Result<Vec<Value>, anyhow::Error> {
        let mut items = vec![];
        let mut next = Some(first);
        while let Some(url) = next.take() {
            let mut page = self.get(&url).await?;
            if let Value::Array(listed) = page[key].take() {
                items.extend(listed);
            }
            next = match (
                page["next_page_uri"].as_str(),
                page["meta"]["next_page_url"].as_str(),
            ) {
                (Some(path), _) if !path.is_empty() => Some(format!("{}{path}", self.hosts.api)),
                (_, Some(url)) if !url.is_empty() => Some(url.to_string()),
                _ => None,
            };
        }
        Ok(items)
    }

    /// The texts created in `range`, newest first as Twilio lists them. Twilio narrows its log only
    /// by day, so the days the range touches are read and the rest dropped here.
    async fn messages(&self, range: Range) -> Result<Vec<Message>, anyhow::Error> {
        let first = format!(
            "{}/2010-04-01/Accounts/{}/Messages.json?PageSize=1000&DateSent%3E={}&DateSent%3C={}",
            self.hosts.api,
            self.account,
            range.start.format("%Y-%m-%d"),
            (range.end + TimeDelta::days(1)).format("%Y-%m-%d"),
        );
        let mut messages = vec![];
        for listed in self.list(first, "messages").await? {
            let message: Message =
                serde_json::from_value(listed).context("a message Twilio listed is unreadable")?;
            let created = message.created()?;
            if range.start <= created && created < range.end {
                messages.push(message);
            }
        }
        Ok(messages)
    }

    async fn services(&self) -> Result<Vec<Value>, anyhow::Error> {
        self.list(
            format!("{}/v1/Services?PageSize=50", self.hosts.messaging),
            "services",
        )
        .await
    }

    async fn webhooks(&self) -> Result<Webhooks, anyhow::Error> {
        Ok(Webhooks {
            services: self.services().await?,
            numbers: self
                .list(
                    format!(
                        "{}/2010-04-01/Accounts/{}/IncomingPhoneNumbers.json?PageSize=50",
                        self.hosts.api, self.account
                    ),
                    "incoming_phone_numbers",
                )
                .await?,
            conversations: self
                .get(&format!(
                    "{}/v1/Configuration/Webhooks",
                    self.hosts.conversations
                ))
                .await?,
            conversation_addresses: self
                .list(
                    format!(
                        "{}/v1/Configuration/Addresses?PageSize=50",
                        self.hosts.conversations
                    ),
                    "address_configurations",
                )
                .await?,
        })
    }

    async fn campaigns(&self) -> Result<Vec<Campaigns>, anyhow::Error> {
        let mut campaigns = vec![];
        for service in self.services().await? {
            let sid = service["sid"].as_str().unwrap_or_default().to_string();
            campaigns.push(Campaigns {
                campaigns: self
                    .list(
                        format!(
                            "{}/v1/Services/{sid}/Compliance/Usa2p?PageSize=50",
                            self.hosts.messaging
                        ),
                        "compliance",
                    )
                    .await?,
                service,
            });
        }
        Ok(campaigns)
    }

    async fn keys(&self) -> Result<Vec<Key>, anyhow::Error> {
        let listed = self
            .list(
                format!(
                    "{}/2010-04-01/Accounts/{}/Keys.json?PageSize=50",
                    self.hosts.api, self.account
                ),
                "keys",
            )
            .await?;
        let mut keys = vec![];
        for listed in listed {
            let sid = listed["sid"].as_str().unwrap_or_default();
            let mut key = self
                .get(&format!("{}/v1/Keys/{sid}", self.hosts.iam))
                .await?;
            keys.push(Key {
                policy: key["policy"].take(),
                listed,
            });
        }
        Ok(keys)
    }
}

/// A field Twilio may leave null or empty, or "none".
fn or_none(value: &Value) -> &str {
    match value.as_str() {
        Some(s) if !s.is_empty() => s,
        _ => "none",
    }
}

/// A list of strings Twilio gives, joined, or "none".
fn joined(value: &Value) -> String {
    let items: Vec<&str> = value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if items.is_empty() {
        "none".to_string()
    } else {
        items.join(",")
    }
}

/// A date Twilio gives in RFC 2822, in UTC like the rest of the tools.
fn utc_date(value: &Value) -> String {
    value
        .as_str()
        .and_then(|date| DateTime::parse_from_rfc2822(date).ok())
        .map(|date| {
            date.with_timezone(&Utc)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| or_none(value).to_string())
}

/// One line per text, oldest first: when in UTC, its direction, status, error code, from, to and
/// its body, quoted so a line break in it stays on the line.
fn render_messages(messages: Vec<Message>) -> Vec<String> {
    let mut dated: Vec<(DateTime<Utc>, Message)> = messages
        .into_iter()
        .filter_map(|m| m.created().ok().map(|created| (created, m)))
        .collect();
    dated.sort_by_key(|(created, _)| *created);
    dated
        .into_iter()
        .map(|(created, m)| {
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{:?}",
                created.format("%Y-%m-%d %H:%M:%S"),
                m.direction,
                m.status,
                m.error_code
                    .map_or("-".to_string(), |code| code.to_string()),
                m.from,
                m.to,
                m.body
            )
        })
        .collect()
}

/// One line per place a text can go: each service, each number, then Conversations.
fn render_webhooks(webhooks: &Webhooks) -> Vec<String> {
    let mut lines = vec![];
    for service in &webhooks.services {
        let incoming = if service["use_inbound_webhook_on_number"].as_bool() == Some(true) {
            "the number's own webhook"
        } else {
            match or_none(&service["inbound_request_url"]) {
                "none" => "none, kept in the log",
                url => url,
            }
        };
        lines.push(format!(
            "service {} {:?}\tincoming: {incoming}\tstatus callback: {}",
            or_none(&service["sid"]),
            or_none(&service["friendly_name"]),
            or_none(&service["status_callback"]),
        ));
    }
    for number in &webhooks.numbers {
        lines.push(format!(
            "number {}\tincoming: {}\tstatus callback: {}\tvoice: {}",
            or_none(&number["phone_number"]),
            or_none(&number["sms_url"]),
            or_none(&number["status_callback"]),
            or_none(&number["voice_url"]),
        ));
    }
    let routed: Vec<&str> = webhooks
        .conversation_addresses
        .iter()
        .filter_map(|a| a["address"].as_str())
        .collect();
    lines.push(format!(
        "conversations\tpre-event: {}\tpost-event: {}\tnumbers routed in: {}",
        or_none(&webhooks.conversations["pre_webhook_url"]),
        or_none(&webhooks.conversations["post_webhook_url"]),
        if routed.is_empty() {
            "none".to_string()
        } else {
            routed.join(",")
        },
    ));
    lines
}

/// Each campaign and its status, then why it was refused and the replies Twilio sends for its
/// keywords.
fn render_campaigns(campaigns: &[Campaigns]) -> Vec<String> {
    let mut lines = vec![];
    for Campaigns { service, campaigns } in campaigns {
        for campaign in campaigns {
            lines.push(format!(
                "campaign {} on service {} {:?}\t{}",
                or_none(&campaign["sid"]),
                or_none(&service["sid"]),
                or_none(&service["friendly_name"]),
                or_none(&campaign["campaign_status"]),
            ));
            for error in campaign["errors"].as_array().into_iter().flatten() {
                lines.push(format!(
                    "  error {} on {}: {}",
                    error["error_code"],
                    joined(&error["fields"]),
                    or_none(&error["description"]),
                ));
            }
            for (name, message, keywords) in [
                ("help", "help_message", "help_keywords"),
                ("opt-out", "opt_out_message", "opt_out_keywords"),
                ("opt-in", "opt_in_message", "opt_in_keywords"),
            ] {
                let reply = match or_none(&campaign[message]) {
                    "none" => "none".to_string(),
                    reply => format!("{reply:?}"),
                };
                lines.push(format!(
                    "  {name} on {}: {reply}",
                    joined(&campaign[keywords])
                ));
            }
        }
    }
    lines
}

/// One line per key: its id, name, when it was made, and the permissions it holds.
fn render_keys(keys: &[Key]) -> Vec<String> {
    keys.iter()
        .map(|key| {
            let allowed = match joined(&key.policy["allow"]).as_str() {
                "none" => "no policy: a standard key, most of the account".to_string(),
                allowed => allowed.to_string(),
            };
            format!(
                "{}\t{:?}\tcreated {}\t{allowed}",
                or_none(&key.listed["sid"]),
                or_none(&key.listed["friendly_name"]),
                utc_date(&key.listed["date_created"]),
            )
        })
        .collect()
}

#[cfg(test)]
mod test {
    use std::sync::{Arc, Mutex};

    use axum::{
        extract::{Query, State},
        http::{HeaderMap, StatusCode},
        routing::get,
        Json, Router,
    };
    use chrono::{TimeZone, Utc};
    use serde_json::{json, Value};

    use super::{
        render_campaigns, render_keys, render_messages, render_webhooks, Campaigns, Hosts, Key,
        Message, Twilio, Webhooks,
    };
    use crate::cmd::tool::window::Range;

    const ACCOUNT: &str = "AC00000000000000000000000000000001";
    const TOKEN: &str = "a-token";

    fn message(date_created: &str, direction: &str, error_code: Option<i64>, body: &str) -> Value {
        json!({
            "date_created": date_created,
            "direction": direction,
            "status": if error_code.is_some() { "failed" } else { "received" },
            "error_code": error_code,
            "from": "+15555550123",
            "to": "+15555550100",
            "body": body,
        })
    }

    /// A stand-in for Twilio's message log: two pages, newest first as Twilio lists them,
    /// answering only the account's own credentials. It keeps the query of every request.
    async fn fake_twilio() -> (Twilio, Arc<Mutex<Vec<Value>>>) {
        let queries = Arc::new(Mutex::new(vec![]));
        let path = format!("/2010-04-01/Accounts/{ACCOUNT}/Messages.json");
        let next = format!("{path}?Page=1");
        let app = Router::new()
            .route(
                &path,
                get(
                    move |State(queries): State<Arc<Mutex<Vec<Value>>>>,
                          headers: HeaderMap,
                          Query(query): Query<Value>| async move {
                        let expected = format!(
                            "Basic {}",
                            <base64ct::Base64 as base64ct::Encoding>::encode_string(
                                format!("{ACCOUNT}:{TOKEN}").as_bytes()
                            )
                        );
                        if headers.get("authorization").and_then(|v| v.to_str().ok())
                            != Some(expected.as_str())
                        {
                            return (StatusCode::UNAUTHORIZED, Json(json!({ "code": 20003 })));
                        }
                        queries.lock().unwrap().push(query.clone());
                        let page = if query["Page"] == "1" {
                            json!({
                                "messages": [
                                    message("Thu, 24 Dec 2026 00:09:59 +0000", "inbound", None, "HELP"),
                                    message("Wed, 23 Dec 2026 22:00:00 +0000", "inbound", None, "too early"),
                                ],
                                "next_page_uri": null,
                            })
                        } else {
                            json!({
                                "messages": [
                                    message("Thu, 24 Dec 2026 00:14:35 +0000", "outbound-api", Some(30034), "code"),
                                    message("Thu, 24 Dec 2026 00:12:39 +0000", "inbound", None, "START"),
                                ],
                                "next_page_uri": next,
                            })
                        };
                        (StatusCode::OK, Json(page))
                    },
                ),
            )
            .with_state(queries.clone());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let hosts = Hosts {
            api: base.clone(),
            messaging: base.clone(),
            conversations: base.clone(),
            iam: base,
        };
        (Twilio::new(hosts, ACCOUNT, TOKEN), queries)
    }

    #[tokio::test]
    async fn messages_reads_every_page_and_keeps_the_window() {
        let (twilio, queries) = fake_twilio().await;
        let range = Range {
            start: Utc.with_ymd_and_hms(2026, 12, 24, 0, 0, 0).unwrap(),
            end: Utc.with_ymd_and_hms(2026, 12, 24, 1, 0, 0).unwrap(),
        };

        let bodies: Vec<String> = twilio
            .messages(range)
            .await
            .unwrap()
            .into_iter()
            .map(|m| m.body)
            .collect();

        assert_eq!(bodies, ["code", "START", "HELP"]);
        // Twilio narrows the log by day; the window's own hours are kept here.
        let queries = queries.lock().unwrap();
        assert_eq!(queries[0]["DateSent>"], "2026-12-24");
        assert_eq!(queries[0]["DateSent<"], "2026-12-25");
    }

    #[tokio::test]
    async fn messages_says_why_twilio_refused() {
        let (twilio, _) = fake_twilio().await;
        let wrong = Twilio::new(
            Hosts {
                api: twilio.hosts.api.clone(),
                messaging: String::new(),
                conversations: String::new(),
                iam: String::new(),
            },
            ACCOUNT,
            "the-wrong-token",
        );
        let range = Range {
            start: Utc.with_ymd_and_hms(2026, 12, 24, 0, 0, 0).unwrap(),
            end: Utc.with_ymd_and_hms(2026, 12, 24, 1, 0, 0).unwrap(),
        };

        let refused = wrong.messages(range).await.unwrap_err().to_string();

        assert!(refused.contains("401"), "{refused}");
    }

    #[test]
    fn render_messages_oldest_first_with_errors_and_bodies_quoted() {
        let messages: Vec<Message> = serde_json::from_value(json!([
            message(
                "Thu, 24 Dec 2026 00:14:35 +0000",
                "outbound-api",
                Some(30034),
                "your code"
            ),
            message(
                "Thu, 24 Dec 2026 00:09:59 +0000",
                "inbound",
                None,
                "HELP\nplease"
            ),
        ]))
        .unwrap();

        assert_eq!(
            render_messages(messages),
            [
                "2026-12-24 00:09:59\tinbound\treceived\t-\t+15555550123\t+15555550100\t\"HELP\\nplease\"",
                "2026-12-24 00:14:35\toutbound-api\tfailed\t30034\t+15555550123\t+15555550100\t\"your code\"",
            ]
        );
    }

    #[test]
    fn render_webhooks_says_where_each_text_goes() {
        let webhooks = Webhooks {
            services: vec![
                json!({
                    "sid": "MG1", "friendly_name": "A2P",
                    "inbound_request_url": "https://www.typesofants.org/api/webhooks/twilio",
                    "use_inbound_webhook_on_number": false,
                    "status_callback": "https://www.typesofants.org/api/webhooks/twilio",
                }),
                json!({
                    "sid": "MG2", "friendly_name": "Old",
                    "inbound_request_url": null,
                    "use_inbound_webhook_on_number": true,
                    "status_callback": null,
                }),
                json!({
                    "sid": "MG3", "friendly_name": "Quiet",
                    "inbound_request_url": null,
                    "use_inbound_webhook_on_number": false,
                    "status_callback": null,
                }),
            ],
            numbers: vec![json!({
                "phone_number": "+19706724955",
                "sms_url": "https://demo.twilio.com/welcome/sms/reply",
                "status_callback": "",
                "voice_url": "",
            })],
            conversations: json!({ "pre_webhook_url": null, "post_webhook_url": "https://example.com/post" }),
            conversation_addresses: vec![],
        };

        assert_eq!(
            render_webhooks(&webhooks),
            [
                "service MG1 \"A2P\"\tincoming: https://www.typesofants.org/api/webhooks/twilio\tstatus callback: https://www.typesofants.org/api/webhooks/twilio",
                "service MG2 \"Old\"\tincoming: the number's own webhook\tstatus callback: none",
                "service MG3 \"Quiet\"\tincoming: none, kept in the log\tstatus callback: none",
                "number +19706724955\tincoming: https://demo.twilio.com/welcome/sms/reply\tstatus callback: none\tvoice: none",
                "conversations\tpre-event: none\tpost-event: https://example.com/post\tnumbers routed in: none",
            ]
        );
    }

    #[test]
    fn render_campaigns_says_why_one_was_refused() {
        let campaigns = [Campaigns {
            service: json!({ "sid": "MG1", "friendly_name": "A2P" }),
            campaigns: vec![json!({
                "sid": "QE1",
                "campaign_status": "FAILED",
                "errors": [{ "error_code": 30909, "fields": ["MESSAGE_FLOW"], "description": "Message flow doesn't show how people sign up." }],
                "help_message": "Reply STOP to unsubscribe.",
                "help_keywords": ["HELP", "INFO"],
                "opt_out_message": "You have been unsubscribed.",
                "opt_out_keywords": ["STOP"],
                "opt_in_message": null,
                "opt_in_keywords": [],
            })],
        }];

        assert_eq!(
            render_campaigns(&campaigns),
            [
                "campaign QE1 on service MG1 \"A2P\"\tFAILED",
                "  error 30909 on MESSAGE_FLOW: Message flow doesn't show how people sign up.",
                "  help on HELP,INFO: \"Reply STOP to unsubscribe.\"",
                "  opt-out on STOP: \"You have been unsubscribed.\"",
                "  opt-in on none: none",
            ]
        );
    }

    #[test]
    fn render_keys_lists_what_each_key_may_do() {
        let keys = [
            Key {
                listed: json!({ "sid": "SK1", "friendly_name": "sending", "date_created": "Wed, 23 Dec 2026 23:45:03 +0000" }),
                policy: json!({ "allow": ["/twilio/messaging/messages/create"] }),
            },
            Key {
                listed: json!({ "sid": "SK2", "friendly_name": "old", "date_created": "Mon, 01 Jun 2026 10:00:00 +0000" }),
                policy: Value::Null,
            },
        ];

        assert_eq!(
            render_keys(&keys),
            [
                "SK1\t\"sending\"\tcreated 2026-12-23 23:45:03\t/twilio/messaging/messages/create",
                "SK2\t\"old\"\tcreated 2026-06-01 10:00:00\tno policy: a standard key, most of the account",
            ]
        );
    }
}
