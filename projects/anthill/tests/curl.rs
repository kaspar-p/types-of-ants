use std::process::Command;

use ant_library_test::consul_fixture::ConsulFixture;

/// The response is ah curl's output, for `| jq`, and its logs stay on stderr beside it.
#[tokio::test]
async fn ah_curl_prints_the_body_to_stdout() {
    let consul = ConsulFixture::new().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = axum::Router::new().route(
        "/api/alerts",
        axum::routing::get(|| async { r#"[{"alertname":"host.down"}]"# }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    reqwest::Client::new()
        .put(format!(
            "http://127.0.0.1:{}/v1/agent/service/register",
            consul.port()
        ))
        .json(&serde_json::json!({
            "Name": "ant-siren",
            "Address": "127.0.0.1",
            "Port": port,
            "Tags": ["typesofants:service"],
            "Meta": {"role": "dev"},
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // ah finds dev's Consul through the repository's secrets/dev/build.cfg.
    let repository = tempfile::tempdir().unwrap();
    git2::Repository::init(repository.path()).unwrap();
    let status = Command::new("git")
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args(["commit", "--allow-empty", "--quiet", "-m", "test"])
        .current_dir(repository.path())
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::create_dir_all(repository.path().join("secrets/dev")).unwrap();
    std::fs::write(
        repository.path().join("secrets/dev/build.cfg"),
        format!("ANT_MATCHMAKER_HTTP_PORT={}\n", consul.port()),
    )
    .unwrap();

    let output = tokio::task::spawn_blocking(move || {
        Command::new(env!("CARGO_BIN_EXE_anthill"))
            .args(["curl", "ant-siren/api/alerts"])
            .current_dir(repository.path())
            .output()
            .unwrap()
    })
    .await
    .unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        r#"[{"alertname":"host.down"}]"#
    );
    assert!(!stderr.contains("host.down"), "{stderr}");
}
