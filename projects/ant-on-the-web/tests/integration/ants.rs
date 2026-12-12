use crate::fixture::{FixtureOptions, TestFixture};
use ant_data_farm::{ants::AntId, releases::AntReleaseRequest};
use ant_on_the_web::{
    ants::{
        CreateReleaseRequest, CreateReleaseResponse, DeclineAntRequest, DeclinedAntsRequest,
        DeclinedAntsResponse, FavoriteAntRequest, FavoriteAntResponse, GetReleaseRequest,
        GetReleaseResponse, LatestAntsResponse, LatestReleaseResponse, ReleasedAntsResponse,
        SuggestionRequest, SuggestionResponse, TotalResponse, UnfavoriteAntRequest,
        UnreleasedAntsResponse,
    },
    err::ValidationError,
};
use http::StatusCode;
use tracing_test::traced_test;
use uuid::Uuid;

/// Connections every request has taken from the pool so far.
fn checkouts(fixture: &TestFixture) -> u64 {
    fixture.state.dao.pool.state().statistics.get_started
}

/// Waits for what a request spawned, the telemetry it writes, to give its connection back.
async fn settled(fixture: &TestFixture) {
    for _ in 0..50 {
        let state = fixture.state.dao.pool.state();
        if state.connections == state.idle_connections {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
}

/// Every request finds its user, or "nobody", picks a random ant for its x-ant header and writes a
/// page visit, one query each however many users there are, and the count is one more.
#[tokio::test]
#[traced_test]
async fn ants_total_returns_200_taking_four_database_connections() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    for n in 0..10 {
        fixture
            .state
            .dao
            .users
            .create_user(
                format!("user{n}"),
                "password".to_string(),
                "user".to_string(),
            )
            .await
            .unwrap();
    }
    settled(&fixture).await;

    let before = checkouts(&fixture);
    let res = fixture.client.get("/api/ants/total").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    settled(&fixture).await;

    assert_eq!(checkouts(&fixture) - before, 4);
}

/// The site always shows every released ant, so they come in one response.
#[tokio::test]
#[traced_test]
async fn ants_released_ants_returns_200_every_released_ant_without_a_page() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = fixture.client.get("/api/ants/released-ants").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    let ants: ReleasedAntsResponse = res.json().await;

    let total: TotalResponse = fixture
        .client
        .get("/api/ants/total")
        .send()
        .await
        .json()
        .await;
    assert_eq!(ants.ants.len() as i64, total.total);
    assert!(!ants.has_next_page);
}

#[tokio::test]
#[traced_test]
async fn ants_released_ants_returns_200_with_favorite_info_only_if_user_logged_in() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let ant_id = {
        let res = fixture
            .client
            .get("/api/ants/released-ants?page=0")
            .header("Cookie", &cookie)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body: ReleasedAntsResponse = res.json().await;
        body.ants.first().unwrap().ant_id.clone()
    };

    {
        let res = fixture
            .client
            .post("/api/ants/favorite")
            .header("Cookie", &cookie)
            .json(&FavoriteAntRequest {
                ant_id: ant_id.clone(),
            })
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    // After favoriting, released-ants should return favoritedAt as a Unix timestamp (number).
    {
        let res = fixture
            .client
            .get("/api/ants/released-ants?page=0")
            .header("Cookie", &cookie)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);

        let raw: serde_json::Value = res.json().await;
        let favorited_ant = raw["ants"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["antId"] == ant_id.to_string())
            .unwrap();

        assert!(
            favorited_ant["favoritedAt"].is_number(),
            "favoritedAt in released-ants must be a Unix timestamp (number) — got: {}",
            favorited_ant["favoritedAt"]
        );
    }
}

#[tokio::test]
#[traced_test]
async fn ants_suggest_returns_200_with_user_if_authenticated() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = SuggestionRequest {
            suggestion_content: "some ant content".to_string(),
        };
        let res = fixture
            .client
            .post("/api/ants/suggest")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }
}

#[tokio::test]
#[traced_test]
async fn ants_suggest_returns_200_even_if_not_authenticated() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let req = SuggestionRequest {
        suggestion_content: "some ant content".to_string(),
    };
    let res = fixture
        .client
        .post("/api/ants/suggest")
        .json(&req)
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
#[traced_test]
async fn ants_suggest_returns_200_with_weak_authentication() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    {
        let req = SuggestionRequest {
            suggestion_content: "some ant content".to_string(),
        };
        let res = fixture
            .client
            .post("/api/ants/suggest")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }
}

#[tokio::test]
#[traced_test]
async fn ants_favorite_returns_401_if_not_authenticated() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = FavoriteAntRequest {
            ant_id: AntId(Uuid::new_v4()),
        };
        let res = fixture
            .client
            .post("/api/ants/favorite")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    {
        let req = FavoriteAntRequest {
            ant_id: AntId(Uuid::new_v4()),
        };
        let res = fixture
            .client
            .post("/api/ants/favorite")
            .json(&req)
            .header("Cookie", "typesofants_auth=something-bad")
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
#[traced_test]
async fn ants_favorite_returns_400_if_no_such_ant() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = FavoriteAntRequest {
            ant_id: AntId(Uuid::nil()),
        };
        let res = fixture
            .client
            .post("/api/ants/favorite")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let body: ValidationError = res.json().await;

        assert_eq!(body.errors.len(), 1);
        assert_eq!(body.errors.first().unwrap().field.clone().unwrap(), "antId");
        assert_eq!(body.errors.first().unwrap().msg, "No such ant.");
    }
}

#[tokio::test]
#[traced_test]
async fn ants_favorite_returns_200_idempotently() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let ant_id = {
        let res = fixture
            .client
            .get("/api/ants/latest-ants")
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: LatestAntsResponse = res.json().await;

        body.ants.first().unwrap().ant_id
    };

    let t1 = {
        let req = FavoriteAntRequest {
            ant_id: ant_id.clone(),
        };
        let res = fixture
            .client
            .post("/api/ants/favorite")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let raw: serde_json::Value = res.json().await;
        assert!(
            raw["favoritedAt"].is_number(),
            "favoritedAt must be a Unix timestamp (number), not a string — got: {}",
            raw["favoritedAt"]
        );
        let body: FavoriteAntResponse = serde_json::from_value(raw).unwrap();

        body.favorited_at
    };

    let t2 = {
        let req = FavoriteAntRequest {
            ant_id: ant_id.clone(),
        };
        let res = fixture
            .client
            .post("/api/ants/favorite")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let raw: serde_json::Value = res.json().await;
        assert!(
            raw["favoritedAt"].is_number(),
            "favoritedAt must be a Unix timestamp (number), not a string — got: {}",
            raw["favoritedAt"]
        );
        let body: FavoriteAntResponse = serde_json::from_value(raw).unwrap();

        body.favorited_at
    };

    assert_eq!(t1, t2);
}

#[tokio::test]
#[traced_test]
async fn ants_unfavorite_returns_401_if_not_authenticated() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = FavoriteAntRequest {
            ant_id: AntId(Uuid::new_v4()),
        };
        let res = fixture
            .client
            .post("/api/ants/unfavorite")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    {
        let req = FavoriteAntRequest {
            ant_id: AntId(Uuid::new_v4()),
        };
        let res = fixture
            .client
            .post("/api/ants/unfavorite")
            .json(&req)
            .header("Cookie", "typesofants_auth=something-bad")
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
#[traced_test]
async fn ants_unfavorite_returns_400_if_no_such_ant() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = FavoriteAntRequest {
            ant_id: AntId(Uuid::nil()),
        };
        let res = fixture
            .client
            .post("/api/ants/unfavorite")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let body: ValidationError = res.json().await;

        assert_eq!(body.errors.len(), 1);
        assert_eq!(body.errors.first().unwrap().field.clone().unwrap(), "antId");
        assert_eq!(body.errors.first().unwrap().msg, "No such ant.");
    }
}

#[tokio::test]
#[traced_test]
async fn ants_unfavorite_returns_200_idempotently_and_unfavorites() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let ant_id = {
        let res = fixture
            .client
            .get("/api/ants/latest-ants")
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: LatestAntsResponse = res.json().await;

        body.ants.first().unwrap().ant_id
    };

    let t1 = {
        let req = FavoriteAntRequest {
            ant_id: ant_id.clone(),
        };
        let res = fixture
            .client
            .post("/api/ants/favorite")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let body: FavoriteAntResponse = res.json().await;

        body.favorited_at
    };

    {
        let req = UnfavoriteAntRequest {
            ant_id: ant_id.clone(),
        };
        let res = fixture
            .client
            .post("/api/ants/unfavorite")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    };

    let t2 = {
        let req = FavoriteAntRequest {
            ant_id: ant_id.clone(),
        };
        let res = fixture
            .client
            .post("/api/ants/favorite")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let body: FavoriteAntResponse = res.json().await;

        body.favorited_at
    };

    assert_ne!(t1, t2);
    assert!(t2 > t1);
}

#[tokio::test]
#[traced_test]
async fn ants_release_post_returns_401_if_not_admin() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = CreateReleaseRequest {
            label: "release".to_string(),
            ants: vec![],
        };
        let res = fixture
            .client
            .post("/api/ants/release")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
#[traced_test]
async fn ants_release_post_returns_200_if_release_made() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;

    let ants = {
        let res1 = fixture
            .client
            .post("/api/ants/suggest")
            .header("Cookie", &cookie)
            .json(&SuggestionRequest {
                suggestion_content: "ant suggestion!".to_string(),
            })
            .send()
            .await;

        assert_eq!(res1.status(), StatusCode::OK);
        let body1: SuggestionResponse = res1.json().await;

        let res2 = fixture
            .client
            .post("/api/ants/suggest")
            .header("Cookie", &cookie)
            .json(&SuggestionRequest {
                suggestion_content: "other ant suggestion!".to_string(),
            })
            .send()
            .await;

        assert_eq!(res2.status(), StatusCode::OK);
        let body2: SuggestionResponse = res2.json().await;

        &[body1.ant, body2.ant]
    };

    let latest1 = {
        let res = fixture.client.get("/api/ants/latest-ants").send().await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: LatestAntsResponse = res.json().await;

        body
    };

    let release = {
        let req = CreateReleaseRequest {
            label: "release".to_string(),
            ants: vec![
                AntReleaseRequest {
                    ant_id: ants[0].ant_id,
                    overwrite_content: None,
                },
                AntReleaseRequest {
                    ant_id: ants[1].ant_id,
                    overwrite_content: Some("something else, didn't like that one".to_string()),
                },
            ],
        };

        let res = fixture
            .client
            .post("/api/ants/release")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let body: CreateReleaseResponse = res.json().await;

        body.release
    };

    let latest2 = {
        let res = fixture.client.get("/api/ants/latest-ants").send().await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: LatestAntsResponse = res.json().await;

        body
    };

    assert_ne!(latest1, latest2);
    assert_eq!(latest1.release + 1, latest2.release);
    assert_eq!(latest2.release, release);
}

#[tokio::test]
#[traced_test]
async fn ants_release_post_returns_400_if_validation_error() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;

    // prereq: suggest 1000 things
    let mut ids: Vec<AntId> = vec![];
    {
        for i in 0..1000 {
            let res = fixture
                .client
                .post("/api/ants/suggest")
                .header("Cookie", &cookie)
                .json(&SuggestionRequest {
                    suggestion_content: format!("ant suggestion {}", i),
                })
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
            let body: SuggestionResponse = res.json().await;

            ids.push(body.ant.ant_id);
        }
    }

    // 400 if no ants included
    {
        let req = CreateReleaseRequest {
            label: "release".to_string(),
            ants: vec![],
        };
        let res = fixture
            .client
            .post("/api/ants/release")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let body: ValidationError = res.json().await;
        assert_eq!(body.errors.first().unwrap().field.clone().unwrap(), "ants");
        assert_eq!(body.errors.first().unwrap().msg, "Ants cannot be empty.");
    }

    // 400 if too many ants included
    {
        let req = CreateReleaseRequest {
            label: "release".to_string(),
            ants: ids
                .iter()
                .map(|id| AntReleaseRequest {
                    ant_id: *id,
                    overwrite_content: None,
                })
                .collect(),
        };
        let res = fixture
            .client
            .post("/api/ants/release")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let body: ValidationError = res.json().await;
        assert_eq!(body.errors.first().unwrap().field.clone().unwrap(), "ants");
        assert_eq!(
            body.errors.first().unwrap().msg,
            "Ants too long, cannot exceed 256."
        );
    }

    // 400 if duplicate ants included
    {
        let req = CreateReleaseRequest {
            label: "release".to_string(),
            ants: vec![
                AntReleaseRequest {
                    ant_id: ids[0],
                    overwrite_content: None,
                },
                AntReleaseRequest {
                    ant_id: ids[0],
                    overwrite_content: None,
                },
            ],
        };
        let res = fixture
            .client
            .post("/api/ants/release")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let body: ValidationError = res.json().await;
        assert_eq!(body.errors.first().unwrap().field.clone().unwrap(), "ants");
        assert_eq!(
            body.errors.first().unwrap().msg,
            format!("Ant {} suggested more than once.", ids[0])
        );
    }

    // 400 if some ants are already released
    {
        let released_ant = {
            let res = fixture.client.get("/api/ants/latest-ants").send().await;

            assert_eq!(res.status(), StatusCode::OK);
            let body: LatestAntsResponse = res.json().await;

            body.ants[0].clone()
        };

        let req = CreateReleaseRequest {
            label: "release".to_string(),
            ants: vec![AntReleaseRequest {
                ant_id: released_ant.ant_id.clone(),
                overwrite_content: None,
            }],
        };
        let res = fixture
            .client
            .post("/api/ants/release")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let body: ValidationError = res.json().await;
        assert_eq!(body.errors.first().unwrap().field.clone().unwrap(), "ants");
        assert_eq!(
            body.errors.first().unwrap().msg,
            format!(
                "Only unreleased ants may be suggested, ant {} is {}",
                released_ant.ant_id, released_ant.status
            )
        );
    }

    // 400 if overwrite_content too short
    {
        let req = CreateReleaseRequest {
            label: "release".to_string(),
            ants: vec![AntReleaseRequest {
                ant_id: ids[0],
                overwrite_content: Some("".to_string()),
            }],
        };
        let res = fixture
            .client
            .post("/api/ants/release")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let body: ValidationError = res.json().await;
        assert_eq!(
            body.errors.first().unwrap().field.clone().unwrap(),
            "content"
        );
        assert_eq!(
            body.errors.first().unwrap().msg,
            "Ant content must be between 3 and 100 characters."
        );
    }

    // 400 if overwrite_content too long
    {
        let req = CreateReleaseRequest {
            label: "release".to_string(),
            ants: vec![AntReleaseRequest {
                ant_id: ids[0],
                overwrite_content: Some("text".repeat(100).to_string()),
            }],
        };
        let res = fixture
            .client
            .post("/api/ants/release")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let body: ValidationError = res.json().await;
        assert_eq!(
            body.errors.first().unwrap().field.clone().unwrap(),
            "content"
        );
        assert_eq!(
            body.errors.first().unwrap().msg,
            "Ant content must be between 3 and 100 characters."
        );
    }

    // 400 if some ant didn't exist
    {
        let req = CreateReleaseRequest {
            label: "release".to_string(),
            ants: vec![AntReleaseRequest {
                ant_id: AntId(Uuid::nil()),
                overwrite_content: None,
            }],
        };
        let res = fixture
            .client
            .post("/api/ants/release")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let body: ValidationError = res.json().await;
        assert_eq!(body.errors.first().unwrap().field.clone().unwrap(), "ants");
        assert_eq!(
            body.errors.first().unwrap().msg,
            format!("No such ant: {}", Uuid::nil()),
        );
    }
}

#[tokio::test]
#[traced_test]
async fn ants_release_get_returns_200_same_as_latest_release() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let latest_release = {
        let res = fixture.client.get("/api/ants/latest-release").send().await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: LatestReleaseResponse = res.json().await;
        body
    };

    {
        let req = GetReleaseRequest {
            release: latest_release.release.release_number,
        };
        let res = fixture
            .client
            .get("/api/ants/release")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: GetReleaseResponse = res.json().await;

        assert_eq!(latest_release.release, body.release);
    }
}

#[tokio::test]
#[traced_test]
async fn ants_release_get_returns_404_if_no_such_release() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = GetReleaseRequest { release: 99999 };
        let res = fixture
            .client
            .get("/api/ants/release")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
#[traced_test]
async fn ants_decline_returns_4xx_if_not_admin() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = DeclineAntRequest {
            ant_id: AntId(Uuid::nil()),
        };
        let res = fixture
            .client
            .post("/api/ants/decline")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    {
        let req = DeclineAntRequest {
            ant_id: AntId(Uuid::nil()),
        };
        let res = fixture
            .client
            .post("/api/ants/decline")
            .header("Cookie", "typesofants_auth=bad")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = DeclineAntRequest {
            ant_id: AntId(Uuid::nil()),
        };
        let res = fixture
            .client
            .post("/api/ants/decline")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
#[traced_test]
async fn ants_decline_returns_400_if_ant_not_exists() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;

    {
        let req = DeclineAntRequest {
            ant_id: AntId(Uuid::nil()),
        };
        let res = fixture
            .client
            .post("/api/ants/decline")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let body: ValidationError = res.json().await;
        assert_eq!(body.errors.len(), 1);
        assert_eq!(body.errors[0].field.clone().unwrap(), "ant_id");
        assert_eq!(body.errors[0].msg, "No such ant.");
    }
}

#[tokio::test]
#[traced_test]
async fn ants_decline_returns_400_if_ant_already_declined_or_released() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;

    {
        let declined_ant = {
            let res = fixture
                .client
                .get("/api/ants/declined-ants")
                .header("Cookie", &cookie)
                .json(&DeclinedAntsRequest { page: 0 })
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
            let body: DeclinedAntsResponse = res.json().await;

            body.ants.last().unwrap().ant_id
        };

        {
            let req = DeclineAntRequest {
                ant_id: declined_ant.clone(),
            };
            let res = fixture
                .client
                .post("/api/ants/decline")
                .header("Cookie", &cookie)
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::BAD_REQUEST);

            let body: ValidationError = res.json().await;
            assert_eq!(body.errors.len(), 1);
            assert_eq!(body.errors[0].field.clone().unwrap(), "ant_id");
            assert_eq!(body.errors[0].msg, "Ant already declined.");
        }
    }

    {
        let released_ant = {
            let res = fixture
                .client
                .get("/api/ants/released-ants?page=0")
                .header("Cookie", &cookie)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
            let body: ReleasedAntsResponse = res.json().await;

            body.ants.first().unwrap().ant_id
        };

        {
            let req = DeclineAntRequest {
                ant_id: released_ant.clone(),
            };
            let res = fixture
                .client
                .post("/api/ants/decline")
                .header("Cookie", &cookie)
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::BAD_REQUEST);

            let body: ValidationError = res.json().await;
            assert_eq!(body.errors.len(), 1);
            assert_eq!(body.errors[0].field.clone().unwrap(), "ant_id");
            assert_eq!(body.errors[0].msg, "Ant already released.");
        }
    }
}

#[tokio::test]
#[traced_test]
async fn ants_decline_returns_200_for_declining_new_ant() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;

    let unreleased_ant = {
        let res = fixture
            .client
            .get("/api/ants/unreleased-ants?page=0")
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let body: UnreleasedAntsResponse = res.json().await;

        body.ants.first().unwrap().ant_id
    };

    {
        let req = DeclineAntRequest {
            ant_id: unreleased_ant.clone(),
        };
        let res = fixture
            .client
            .post("/api/ants/decline")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    {
        let req = DeclineAntRequest {
            ant_id: unreleased_ant.clone(),
        };
        let res = fixture
            .client
            .post("/api/ants/decline")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let body: ValidationError = res.json().await;
        assert_eq!(body.errors.len(), 1);
        assert_eq!(body.errors[0].field.clone().unwrap(), "ant_id");
        assert_eq!(body.errors[0].msg, "Ant already declined.");
    }
}
