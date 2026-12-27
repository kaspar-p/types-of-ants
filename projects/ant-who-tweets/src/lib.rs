use ant_data_farm::{ants::Ant, ants::Tweeted, tweets::ScheduledTweet, AntDataFarmClient};
use ant_library::secret::{format::Text, load_secret};
use anyhow::Context;
use chrono::{DateTime, Utc};
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use rand::{distr::Alphanumeric, seq::IteratorRandom, Rng};
use serde::{Deserialize, Serialize};
use tracing::{error, info};

pub mod metrics;

#[derive(Debug, Clone)]
pub struct TwitterCredentials {
    pub handle: String,
    pub consumer_key: String,
    pub consumer_secret: String,
    pub access_token: String,
    pub access_token_secret: String,
}

/// A tweet as Twitter's API answers with one.
#[derive(Debug, Clone, Deserialize)]
pub struct Tweet {
    pub id: String,
    pub text: String,
}

/// A tweet as Twitter's API v2 takes one.
#[derive(Serialize)]
struct NewTweet<'a> {
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply: Option<Reply<'a>>,
}

#[derive(Serialize)]
struct Reply<'a> {
    in_reply_to_tweet_id: &'a str,
}

/// Twitter's answer to a new tweet.
#[derive(Deserialize)]
struct Created {
    data: Tweet,
}

/// RFC 3986's percent-encoding, which OAuth 1.0a signs with: everything but unreserved
/// characters.
fn percent_encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// OAuth 1.0a's Authorization header for a request to `url` with `params`, its query and form
/// fields (a JSON body isn't signed): HMAC-SHA1 over the method, URL and every parameter sorted,
/// keyed with the consumer and token secrets.
fn oauth1_authorization(
    creds: &TwitterCredentials,
    method: &str,
    url: &str,
    params: &[(&str, &str)],
    nonce: &str,
    timestamp: u64,
) -> String {
    let timestamp = timestamp.to_string();
    let oauth = [
        ("oauth_consumer_key", creds.consumer_key.as_str()),
        ("oauth_nonce", nonce),
        ("oauth_signature_method", "HMAC-SHA1"),
        ("oauth_timestamp", timestamp.as_str()),
        ("oauth_token", creds.access_token.as_str()),
        ("oauth_version", "1.0"),
    ];

    let mut signed: Vec<(String, String)> = oauth
        .iter()
        .chain(params)
        .map(|(k, v)| (percent_encode(k), percent_encode(v)))
        .collect();
    signed.sort();
    let signed = signed
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    let base = format!(
        "{method}&{}&{}",
        percent_encode(url),
        percent_encode(&signed)
    );

    let key = format!(
        "{}&{}",
        percent_encode(&creds.consumer_secret),
        percent_encode(&creds.access_token_secret)
    );
    let mut mac =
        Hmac::<sha1::Sha1>::new_from_slice(key.as_bytes()).expect("HMAC takes a key of any length");
    mac.update(base.as_bytes());
    let signature =
        base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());

    let mut header: Vec<(&str, String)> = oauth.iter().map(|(k, v)| (*k, v.to_string())).collect();
    header.push(("oauth_signature", signature));
    header.sort();
    let header = header
        .iter()
        .map(|(k, v)| format!("{k}=\"{}\"", percent_encode(v)))
        .collect::<Vec<_>>()
        .join(", ");
    format!("OAuth {header}")
}

/// Post one tweet as `creds`' account, a reply when `in_reply_to` is a tweet's id.
async fn post_tweet(
    client: &reqwest::Client,
    twitter_url: &str,
    creds: &TwitterCredentials,
    text: &str,
    in_reply_to: Option<&str>,
) -> Result<Tweet, anyhow::Error> {
    // Signed as Twitter's own URL, wherever it's sent.
    let url = format!("{twitter_url}/2/tweets");
    let nonce: String = rand::rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect();
    let now = Utc::now().timestamp() as u64;

    let res = client
        .post(&url)
        .header(
            "authorization",
            oauth1_authorization(creds, "POST", &url, &[], &nonce, now),
        )
        .json(&NewTweet {
            text,
            reply: in_reply_to.map(|id| Reply {
                in_reply_to_tweet_id: id,
            }),
        })
        .send()
        .await?;

    let status = res.status();
    let body = res.text().await?;
    if !status.is_success() {
        anyhow::bail!("twitter answered {status}: {body}");
    }
    Ok(serde_json::from_str::<Created>(&body)?.data)
}

/// Tweet `tweet_content`, then each of `comments` as a reply to it.
async fn post_thread(
    twitter_url: &str,
    creds: &TwitterCredentials,
    tweet_content: String,
    comments: Vec<String>,
) -> Result<Vec<Tweet>, anyhow::Error> {
    info!(
        "Tweeting from @{}, content: {} and comments {}",
        creds.handle,
        tweet_content,
        comments.join("\n")
    );

    let client = reqwest::Client::new();
    let tweet = post_tweet(&client, twitter_url, creds, &tweet_content, None)
        .await
        .context("posting tweet")?;
    info!("tweeted: {:?}", tweet);

    let mut tweets = vec![tweet.clone()];
    for comment in comments {
        let comment_tweet = post_tweet(&client, twitter_url, creds, &comment, Some(&tweet.id))
            .await
            .context("posting comment")?;

        info!("commented: {:?}", comment_tweet);
        tweets.push(comment_tweet);
    }

    Ok(tweets)
}

/// Check if there is a scheduled ant within 24 hours that needs to be tweeted instead. If so, tweet that.
async fn choose_scheduled_ants(
    client: &AntDataFarmClient,
) -> Result<Option<ScheduledTweet>, anyhow::Error> {
    match client.tweets.get_next_scheduled_tweet().await? {
        None => {
            return Ok(None);
        }
        Some(tweet) => {
            let till_scheduled: i64 =
                DateTime::signed_duration_since(tweet.scheduled_at, Utc::now()).num_hours();
            info!("Next scheduled tweet is {} hours away...", till_scheduled);

            // The schedule can be placed anytime that day, could be in the past a bit.
            if till_scheduled < 24 && till_scheduled > -24 {
                return Ok(Some(tweet));
            } else {
                return Ok(None);
            }
        }
    }
}

/// From the entire list of released ants, choose one randomly
async fn choose_random_ant(client: &AntDataFarmClient) -> Result<Ant, anyhow::Error> {
    let ants = client
        .ants
        .get_all_released()
        .await?
        .into_iter()
        .filter(|ant| ant.tweeted == Tweeted::NotTweeted)
        .collect::<Vec<Ant>>();
    let ant = ants
        .into_iter()
        .choose(&mut rand::rng())
        .unwrap_or_else(|| panic!("Failed to get a random choice!"))
        .clone();

    return Ok(ant);
}

pub async fn cron_tweet(
    config: Config,
    client: &AntDataFarmClient,
) -> Result<Vec<Tweet>, anyhow::Error> {
    info!("Starting cron_tweet()...");

    info!("Getting random ant choice...");
    if let Some(tweet) = choose_scheduled_ants(client).await? {
        info!("Tweeting scheduled tweet...");

        let mut tweet_content: String = "".to_owned();
        tweet_content.push_str(tweet.tweet_prefix.unwrap_or("".to_string()).as_str());
        for ant in tweet.ants_to_tweet.iter() {
            tweet_content.push_str(ant.ant_content.as_str());
            tweet_content.push('\n');
        }
        tweet_content.push_str(tweet.tweet_suffix.unwrap_or("".to_string()).as_str());

        let tweets = post_thread(
            &config.twitter_url,
            &config.twitter,
            tweet_content,
            vec![format!(
                "tweet scheduled by: {}",
                tweet.scheduled_by_user_name
            )],
        )
        .await?;

        for ant in tweet.ants_to_tweet.iter() {
            info!("Saving ant content '{}' as tweeted...", ant.ant_content);
            client.ants.add_ant_tweet(&ant.ant_id).await?;
        }

        info!("Marking {} as tweeted...", tweet.scheduled_tweet_id);
        client
            .tweets
            .mark_scheduled_tweet_tweeted(tweet.scheduled_tweet_id)
            .await?;

        info!("Cron tasks done, exiting...");
        return Ok(tweets);
    } else {
        let random_ant = choose_random_ant(client).await?;

        info!("Tweeting...");
        let tweets = post_thread(
            &config.twitter_url,
            &config.twitter,
            random_ant.ant_name,
            vec![],
        )
        .await?;

        info!("Saving result to DB...");
        client.ants.add_ant_tweet(&random_ant.ant_id).await?;
        info!("Cron tasks done, exiting...");
        return Ok(tweets);
    }
}

/// Runs one scheduled tweet. A failure is logged and counted instead of a panic, the next tweet
/// still goes out on schedule.
pub async fn scheduled_tweet<T>(
    metrics: &metrics::Metrics,
    tweet: impl std::future::Future<Output = Result<T, anyhow::Error>>,
) {
    if let Err(e) = tweet.await {
        error!("ANT-ERR-166: scheduled tweet failed: {e:#}");
        metrics.tweets_failed.inc();
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Twitter's API, like https://api.twitter.com, or a stand-in for it in tests.
    pub twitter_url: String,
    pub twitter: TwitterCredentials,
}

pub fn get_config() -> Result<Config, anyhow::Error> {
    info!("Loading creds from env...");
    dotenv::dotenv()?;

    let config = Config {
        twitter_url: dotenv::var("ANT_WHO_TWEETS_TWITTER_URL")
            .context("Missing ANT_WHO_TWEETS_TWITTER_URL")?,
        twitter: TwitterCredentials {
            handle: dotenv::var("ANT_WHO_TWEETS_HANDLE")
                .with_context(|| format!("Missing ANT_WHO_TWEETS_HANDLE"))?,
            consumer_key: load_secret("twitter_consumer_key")?.parse::<Text>()?.0,
            consumer_secret: load_secret("twitter_consumer_secret")?.parse::<Text>()?.0,
            access_token: load_secret("twitter_access_token")?.parse::<Text>()?.0,
            access_token_secret: load_secret("twitter_access_token_secret")?
                .parse::<Text>()?
                .0,
        },
    };

    info!("Config constructed successfully.");
    return Ok(config);
}

#[cfg(test)]
mod test {
    use std::sync::{Arc, Mutex};

    use ant_library::metrics::Registry;
    use axum::{extract::State, http::HeaderMap, http::StatusCode, routing::post, Json, Router};
    use serde_json::{json, Value};
    use tokio::net::TcpListener;

    use crate::{
        metrics::Metrics, oauth1_authorization, post_thread, scheduled_tweet, TwitterCredentials,
    };

    /// The worked example in Twitter's "Creating a signature" docs.
    #[test]
    fn oauth1_authorization_matches_twitters_example() {
        let creds = TwitterCredentials {
            handle: "twitterapi".to_string(),
            consumer_key: "xvz1evFS4wEEPTGEFPHBog".to_string(),
            consumer_secret: "kAcSOqF21Fu85e7zjz7ZN2U4ZRhfV3WpwPAoE3Z7kBw".to_string(),
            access_token: "370773112-GmHxMAgYyLbNEtIKZeRNFsMKPR9EyMZeS9weJAEb".to_string(),
            access_token_secret: "LswwdoUaIvS8ltyTt5jkRh4J50vUPVVHtR2YPi5kE".to_string(),
        };

        let header = oauth1_authorization(
            &creds,
            "POST",
            "https://api.twitter.com/1.1/statuses/update.json",
            &[
                ("include_entities", "true"),
                (
                    "status",
                    "Hello Ladies + Gentlemen, a signed OAuth request!",
                ),
            ],
            "kYjzVBB8Y0ZFabxSWbWovY3uYSQ2pTgmZeNu2VS4cg",
            1318622958,
        );

        assert_eq!(
            header,
            "OAuth oauth_consumer_key=\"xvz1evFS4wEEPTGEFPHBog\", \
             oauth_nonce=\"kYjzVBB8Y0ZFabxSWbWovY3uYSQ2pTgmZeNu2VS4cg\", \
             oauth_signature=\"hCtSmYh%2BiHYCEqBWrE7C7hYmtUk%3D\", \
             oauth_signature_method=\"HMAC-SHA1\", \
             oauth_timestamp=\"1318622958\", \
             oauth_token=\"370773112-GmHxMAgYyLbNEtIKZeRNFsMKPR9EyMZeS9weJAEb\", \
             oauth_version=\"1.0\""
        );
    }

    /// A tweet as Twitter's API got it.
    #[derive(Clone, Debug)]
    struct Posted {
        authorization: String,
        body: Value,
    }

    type Received = Arc<Mutex<Vec<Posted>>>;

    /// Twitter refuses this text, like a duplicate tweet.
    const REFUSED: &str = "a duplicate tweet";

    async fn tweets(
        State(received): State<Received>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        let mut received = received.lock().unwrap();
        received.push(Posted {
            authorization: headers
                .get("authorization")
                .map(|h| h.to_str().unwrap().to_string())
                .unwrap_or_default(),
            body: body.clone(),
        });

        if body["text"] == REFUSED {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "detail": "You are not allowed to create a Tweet with duplicate content." })),
            );
        }

        let id = received.len().to_string();
        (
            StatusCode::CREATED,
            Json(json!({ "data": { "id": id, "text": body["text"] } })),
        )
    }

    /// A stand-in for Twitter's API, returning its URL and what it received.
    async fn fake_twitter() -> (String, Received) {
        let received: Received = Arc::new(Mutex::new(vec![]));
        let app = Router::new()
            .route("/2/tweets", post(tweets))
            .with_state(received.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        (format!("http://{addr}"), received)
    }

    fn creds() -> TwitterCredentials {
        TwitterCredentials {
            handle: "typesofants".to_string(),
            consumer_key: "consumer-key".to_string(),
            consumer_secret: "consumer-secret".to_string(),
            access_token: "access-token".to_string(),
            access_token_secret: "access-token-secret".to_string(),
        }
    }

    /// A scheduled tweet's comments are replies to it.
    #[tokio::test]
    async fn tweets_returns_201_posts_comments_as_replies() {
        let (url, received) = fake_twitter().await;

        let tweets = post_thread(
            &url,
            &creds(),
            "ant that tweets".to_string(),
            vec!["tweet scheduled by: someone".to_string()],
        )
        .await
        .unwrap();

        assert_eq!(
            tweets.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["1", "2"]
        );
        let received = received.lock().unwrap();
        assert_eq!(received[0].body, json!({ "text": "ant that tweets" }));
        assert_eq!(
            received[1].body,
            json!({
                "text": "tweet scheduled by: someone",
                "reply": { "in_reply_to_tweet_id": "1" }
            })
        );
        for posted in received.iter() {
            assert!(
                posted
                    .authorization
                    .starts_with("OAuth oauth_consumer_key=\"consumer-key\", "),
                "{}",
                posted.authorization
            );
            assert!(posted.authorization.contains("oauth_token=\"access-token\""));
        }
    }

    #[tokio::test]
    async fn tweets_returns_403_is_an_error() {
        let (url, _) = fake_twitter().await;

        let res = post_thread(&url, &creds(), REFUSED.to_string(), vec![]).await;

        assert!(res.is_err());
    }

    #[tokio::test]
    async fn scheduled_tweet_counts_a_failure() {
        let metrics = Metrics::register(&mut Registry::default());

        scheduled_tweet(&metrics, async {
            Err::<(), _>(anyhow::anyhow!("rate limited"))
        })
        .await;

        assert_eq!(metrics.tweets_failed.get(), 1);
    }

    #[tokio::test]
    async fn scheduled_tweet_does_not_count_a_success() {
        let metrics = Metrics::register(&mut Registry::default());

        scheduled_tweet(&metrics, async { Ok(()) }).await;

        assert_eq!(metrics.tweets_failed.get(), 0);
    }
}
