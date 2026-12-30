use ant_printing_press::routes::print::{PrintSecretRequest, PrintedSecret};
use base64ct::{Base64, Encoding};
use chrono::{TimeZone, Utc};
use axum::http::StatusCode;

use crate::fixture::Fixture;

fn stored(name: &str, host: Option<&str>, format: Option<&str>, value: &[u8]) -> PrintSecretRequest {
    PrintSecretRequest {
        secret: PrintedSecret::Stored {
            environment: "prod".to_string(),
            name: name.to_string(),
            host: host.map(str::to_string),
            format: format.map(str::to_string),
            created: Utc.with_ymd_and_hms(2026, 12, 29, 18, 4, 0).unwrap(),
        },
        key: "9b21d4e7".to_string(),
        value: Base64::encode_string(value),
    }
}

#[tokio::test]
async fn print_secret_returns_200_text_value_as_it_is() {
    let press = Fixture::new().await;

    let res = press
        .client
        .post("/print/secret")
        .json(&stored(
            "mailjet_api_key",
            None,
            Some("text"),
            b"f3a9c2e17b4d58a0c6e2914b7d3f8a1c\n",
        ))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    let printed = press.printed();
    for line in [
        "++ typesofants.org secret ++",
        "env:     prod\n",
        "name:    mailjet_api_key\n",
        "host:    -\n",
        "format:  text\n",
        "created: 2026-12-29 18:04 UTC\n",
        "key:     9b21d4e7\n",
        "encoding: text\n",
        "\nf3a9c2e17b4d58a0c6e2914b7d3f8a1c\n",
    ] {
        assert!(printed.contains(line), "no {line:?} in {printed:?}");
    }
}

/// Bytes a printer can't print go on paper as base64, 32 to a line.
#[tokio::test]
async fn print_secret_returns_200_binary_value_as_base64() {
    let press = Fixture::new().await;
    let value: Vec<u8> = (0..32).collect();

    let res = press
        .client
        .post("/print/secret")
        .json(&stored("ant_archive_kek", None, Some("bytes_32"), &value))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    let base64 = Base64::encode_string(&value);
    let printed = press.printed();
    let wrapped = format!("\n{}\n{}\n", &base64[..32], &base64[32..]);
    assert!(printed.contains("encoding: base64\n"), "{printed:?}");
    assert!(printed.contains(&wrapped), "no {wrapped:?} in {printed:?}");
}

#[tokio::test]
async fn print_secret_returns_200_long_name_wrapped() {
    let press = Fixture::new().await;

    let res = press
        .client
        .post("/print/secret")
        .json(&stored(
            "ant_backing_it_up_storage_client_auths",
            Some("antworker005"),
            None,
            b"user:hunter2",
        ))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    let printed = press.printed();
    for line in [
        "name:    ant_backing_it_up_stora\n         ge_client_auths\n",
        "host:    antworker005\n",
        "format:  -\n",
    ] {
        assert!(printed.contains(line), "no {line:?} in {printed:?}");
    }
}

#[tokio::test]
async fn print_secret_returns_200_identity() {
    let press = Fixture::new().await;

    let res = press
        .client
        .post("/print/secret")
        .json(&PrintSecretRequest {
            secret: PrintedSecret::Identity,
            key: "9b21d4e7".to_string(),
            value: Base64::encode_string(b"AGE-SECRET-KEY-PQ-1QQQQ"),
        })
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    let printed = press.printed();
    for line in [
        "name:    secrets-db identity\n",
        "key:     9b21d4e7\n",
        "\nAGE-SECRET-KEY-PQ-1QQQQ\n",
    ] {
        assert!(printed.contains(line), "no {line:?} in {printed:?}");
    }
    assert!(!printed.contains("env:"), "{printed:?}");
}

#[tokio::test]
async fn print_secret_returns_503_no_paper() {
    let press = Fixture::out_of_paper().await;

    let res = press
        .client
        .post("/print/secret")
        .json(&stored("jwt", None, Some("text"), b"hunter2"))
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!press.printed().contains("hunter2"));
}

#[tokio::test]
async fn print_secret_returns_400_value_not_base64() {
    let press = Fixture::new().await;
    let mut request = stored("jwt", None, Some("text"), b"hunter2");
    request.value = "not base64!".to_string();

    let res = press
        .client
        .post("/print/secret")
        .json(&request)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}
