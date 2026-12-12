use crate::fixture::{FixtureOptions, TestFixture};
use futures::StreamExt;
use http::StatusCode;
use tracing::error;
use tracing_test::traced_test;

#[tokio::test]
#[traced_test]
async fn many_parallel_requests_get_429_too_many_requests() {
    let fixture = TestFixture::new(FixtureOptions::new().with_throttle()).await;

    const NUM_REQUESTS: usize = 1000;

    let urls = vec!["/ping"; NUM_REQUESTS];
    let client = fixture.client;

    let responses = futures::stream::iter(urls)
        .map(|url| {
            let client = client.clone();
            tokio::spawn(async move { client.get(url).send().await })
        })
        .buffer_unordered(NUM_REQUESTS);

    let throttles = responses
        .filter_map(|res| async {
            let resp = res.unwrap();
            match resp.status() {
                StatusCode::TOO_MANY_REQUESTS => Some(resp.text().await),
                StatusCode::OK => None,
                _ => {
                    error!("{} {}", resp.status(), resp.text().await);
                    assert!(false);
                    None
                }
            }
        })
        .collect::<Vec<String>>()
        .await;

    assert!(throttles.len() >= 1);
    assert_eq!(throttles.first().unwrap(), "Throttling limit reached.");
}

/// One home or phone has a whole /64 of IPv6 addresses and rotates through them, so a client is its
/// /64, not its address.
#[tokio::test]
#[traced_test]
async fn ping_returns_429_ipv6_addresses_in_one_block() {
    let fixture = TestFixture::new(FixtureOptions::new().with_throttle()).await;

    let mut throttled = 0;
    for i in 0..100 {
        let res = fixture
            .client
            .get("/ping")
            .header("X-Forwarded-For", &format!("2600:4041:5511:8200::{i:x}"))
            .send()
            .await;
        if res.status() == StatusCode::TOO_MANY_REQUESTS {
            throttled += 1;
        }
    }

    assert!(throttled >= 1);
}

#[tokio::test]
#[traced_test]
async fn ping_returns_200_ipv6_addresses_in_different_blocks() {
    let fixture = TestFixture::new(FixtureOptions::new().with_throttle()).await;

    for i in 0..100 {
        let res = fixture
            .client
            .get("/ping")
            .header("X-Forwarded-For", &format!("2600:4041:5511:{i:x}::1"))
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }
}
