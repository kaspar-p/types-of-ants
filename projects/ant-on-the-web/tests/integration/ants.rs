use crate::fixture::{FixtureOptions, TestFixture};
use ant_data_farm::{
    ants::{AntId, AntStatus},
    releases::AntReleaseRequest,
};
use ant_on_the_web::{
    ants::{
        CreateReleaseRequest, CreateReleaseResponse, DeclineAntRequest, DeclinedAntsRequest,
        DeclinedAntsResponse, FavoriteAntRequest, FavoriteAntResponse, GetReleaseRequest,
        GetReleaseResponse, LatestAntsResponse, LatestReleaseResponse, ReleasedAnt,
        ReleasedAntsResponse, SuggestionRequest, SuggestionResponse, TotalResponse,
        UnfavoriteAntRequest, UnreleasedAntsResponse,
    },
    err::ValidationError,
    users::ChangeUsernameRequest,
};
use http::StatusCode;
use tracing_test::traced_test;
use uuid::Uuid;

/// The count is from memory, like the x-ant name, an anonymous visitor is the "nobody" user read
/// once, and the page visit is written after the response. However many users there are, the
/// visit is all it takes.
#[tokio::test]
#[traced_test]
async fn ants_total_returns_200_taking_one_database_connection() {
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
    // The first visit reads the "nobody" user, every later one knows it.
    fixture.client.get("/api/ants/total").send().await;
    fixture.settled().await;

    let before = fixture.checkouts();
    let res = fixture.client.get("/api/ants/total").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    fixture.settled().await;

    assert_eq!(fixture.checkouts() - before, 1);
}

/// The released ants change only with a release, so an anonymous visitor's are from memory: the
/// page visit is the request's only connection.
#[tokio::test]
#[traced_test]
async fn ants_released_ants_returns_200_from_memory() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let first: serde_json::Value = fixture
        .client
        .get("/api/ants/released-ants")
        .send()
        .await
        .json()
        .await;
    fixture.settled().await;

    let before = fixture.checkouts();
    let res = fixture.client.get("/api/ants/released-ants").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    let second: serde_json::Value = res.json().await;
    fixture.settled().await;

    assert_eq!(fixture.checkouts() - before, 1);
    assert_eq!(first, second);
}

/// A browser can hold an auth cookie that no longer verifies, like one signed with a key since
/// replaced. The ants are for anyone, so they're shown as to anyone.
#[tokio::test]
#[traced_test]
async fn ants_released_ants_returns_200_auth_cookie_not_verified() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let res = fixture
        .client
        .get("/api/ants/released-ants")
        .header("Cookie", "typesofants_auth=blahblahblah")
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
}

/// What's in memory is forgotten with a release: the ants it releases are on the next page.
#[tokio::test]
#[traced_test]
async fn ants_released_ants_returns_200_a_new_release_at_once() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;
    let before = released(&fixture).await;
    let total_before = total(&fixture).await;

    let suggested: SuggestionResponse = fixture
        .client
        .post("/api/ants/suggest")
        .header("Cookie", &cookie)
        .json(&SuggestionRequest {
            suggestion_content: "an ant released just now".to_string(),
        })
        .send()
        .await
        .json()
        .await;
    let res = fixture
        .client
        .post("/api/ants/release")
        .header("Cookie", &cookie)
        .json(&CreateReleaseRequest {
            label: "now".to_string(),
            ants: vec![AntReleaseRequest {
                ant_id: suggested.ant.ant_id,
                overwrite_content: None,
            }],
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let after = released(&fixture).await;
    assert_eq!(after.len(), before.len() + 1);
    assert!(after
        .iter()
        .any(|ant| ant.ant_name == "an ant released just now"));
    assert_eq!(total(&fixture).await, total_before + 1);
}

/// A released ant shows who suggested it by their name now, not the one they had.
#[tokio::test]
#[traced_test]
async fn ants_released_ants_returns_200_a_changed_username_at_once() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;
    let suggested: SuggestionResponse = fixture
        .client
        .post("/api/ants/suggest")
        .header("Cookie", &cookie)
        .json(&SuggestionRequest {
            suggestion_content: "an ant whose suggester renames".to_string(),
        })
        .send()
        .await
        .json()
        .await;
    let res = fixture
        .client
        .post("/api/ants/release")
        .header("Cookie", &cookie)
        .json(&CreateReleaseRequest {
            label: "renamed".to_string(),
            ants: vec![AntReleaseRequest {
                ant_id: suggested.ant.ant_id,
                overwrite_content: None,
            }],
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let by = |ants: Vec<ReleasedAnt>| {
        ants.into_iter()
            .find(|ant| ant.ant_id == suggested.ant.ant_id)
            .unwrap()
            .created_by_username
    };
    let before = by(released(&fixture).await);

    let res = fixture
        .client
        .post("/api/users/username")
        .header("Cookie", &cookie)
        .json(&ChangeUsernameRequest {
            username: "renamedadmin".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    assert_ne!(before, "renamedadmin");
    assert_eq!(by(released(&fixture).await), "renamedadmin");
}

/// Every released ant, as an anonymous visitor sees them.
async fn released(fixture: &TestFixture) -> Vec<ReleasedAnt> {
    let res = fixture.client.get("/api/ants/released-ants").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    res.json::<ReleasedAntsResponse>().await.ants
}

/// How many ants are released, as /api/ants/total says.
async fn total(fixture: &TestFixture) -> i64 {
    let res = fixture.client.get("/api/ants/total").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    res.json::<TotalResponse>().await.total
}

/// A logged-in visitor is looked up once, for the ants they favorited and for their page visit
/// alike: the user, their favorites and the visit. The ants are from memory.
#[tokio::test]
#[traced_test]
async fn ants_released_ants_returns_200_looking_up_the_user_once() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;
    fixture.client.get("/api/ants/released-ants").send().await;
    fixture.settled().await;

    let before = fixture.checkouts();
    let res = fixture
        .client
        .get("/api/ants/released-ants")
        .header("Cookie", cookie.as_str())
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    fixture.settled().await;

    assert_eq!(fixture.checkouts() - before, 3);
}

/// The x-ant names are read again once they run out, so every response keeps its header.
#[tokio::test]
#[traced_test]
async fn ants_total_returns_200_with_an_x_ant_header_after_its_names_run_out() {
    let fixture = TestFixture::new(FixtureOptions::new().with_x_ant_names(2)).await;

    for _ in 0..5 {
        let res = fixture.client.get("/api/ants/total").send().await;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(res.headers().get("x-ant").is_some(), "{:?}", res.headers());
        fixture.settled().await;
    }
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

/// A suggestion needs no login, so one from a cookie that no longer verifies is anonymous.
#[tokio::test]
#[traced_test]
async fn ants_suggest_returns_200_auth_cookie_not_verified() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = fixture
        .client
        .post("/api/ants/suggest")
        .header("Cookie", "typesofants_auth=blahblahblah")
        .json(&SuggestionRequest {
            suggestion_content: "some ant content".to_string(),
        })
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

#[tokio::test]
#[traced_test]
async fn ants_unreleased_ants_returns_200_newest_unreleased_ant_first() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;
    let nobody = fixture.state.dao.users.get_nobody().await.unwrap();
    let mut suggested = vec![];
    for name in ["older ant", "newer ant"] {
        let ant = fixture
            .state
            .dao
            .ants
            .add_unreleased_ant(name.to_string(), nobody.user_id, nobody.username.clone())
            .await
            .unwrap();
        suggested.push(ant.ant_id);
    }

    let res = fixture
        .client
        .get("/api/ants/unreleased-ants?page=0")
        .header("Cookie", &cookie)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    let body: UnreleasedAntsResponse = res.json().await;
    let ids = body.ants.iter().map(|a| a.ant_id).collect::<Vec<AntId>>();
    assert_eq!(ids[..2], [suggested[1], suggested[0]]);
    assert!(body.ants.iter().all(|a| a.status == AntStatus::Unreleased));
    assert!(body.ants.is_sorted_by(|a, b| a.created_at >= b.created_at));
}

#[tokio::test]
#[traced_test]
async fn ants_unreleased_ants_returns_404_past_its_last_page() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;

    for page in [-1, 1] {
        let res = fixture
            .client
            .get(&format!("/api/ants/unreleased-ants?page={page}"))
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::NOT_FOUND, "page {page}");
    }
}

#[tokio::test]
#[traced_test]
async fn ants_declined_ants_returns_200_most_recently_declined_first() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;
    let nobody = fixture.state.dao.users.get_nobody().await.unwrap();
    let ant = fixture
        .state
        .dao
        .ants
        .add_unreleased_ant(
            "declined ant".to_string(),
            nobody.user_id,
            nobody.username.clone(),
        )
        .await
        .unwrap();
    let res = fixture
        .client
        .post("/api/ants/decline")
        .header("Cookie", &cookie)
        .json(&DeclineAntRequest { ant_id: ant.ant_id })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let res = fixture
        .client
        .get("/api/ants/declined-ants")
        .header("Cookie", &cookie)
        .json(&DeclinedAntsRequest { page: 0 })
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    let body: DeclinedAntsResponse = res.json().await;
    assert_eq!(body.ants[0].ant_id, ant.ant_id);
    assert!(body.ants.iter().all(|a| a.status == AntStatus::Declined));
}

#[tokio::test]
#[traced_test]
async fn ants_declined_ants_returns_200_with_a_next_page_until_its_last() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;

    let mut page = 0;
    let mut seen = std::collections::HashSet::new();
    loop {
        let res = fixture
            .client
            .get("/api/ants/declined-ants")
            .header("Cookie", &cookie)
            .json(&DeclinedAntsRequest { page })
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK, "page {page}");
        let body: DeclinedAntsResponse = res.json().await;
        assert!(!body.ants.is_empty(), "page {page}");
        assert!(
            body.ants.iter().all(|a| seen.insert(a.ant_id)),
            "page {page}"
        );
        if !body.has_next_page {
            break;
        }
        page += 1;
    }

    let res = fixture
        .client
        .get("/api/ants/declined-ants")
        .header("Cookie", &cookie)
        .json(&DeclinedAntsRequest { page: page + 1 })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
#[traced_test]
async fn ants_declined_ants_returns_404_negative_page() {
    let (fixture, cookie) = TestFixture::with_admin_auth(FixtureOptions::new()).await;

    for page in [-1, i32::MIN] {
        let res = fixture
            .client
            .get("/api/ants/declined-ants")
            .header("Cookie", &cookie)
            .json(&DeclinedAntsRequest { page })
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::NOT_FOUND, "page {page}");
    }
}

/// The home page waits on this: the latest release and its ants are from memory, and the page
/// visit is written after the response.
#[tokio::test]
#[traced_test]
async fn ants_latest_ants_returns_200_taking_one_database_connection() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    // The first visit reads the "nobody" user and the released ants, every later one knows them.
    fixture.client.get("/api/ants/latest-ants").send().await;
    fixture.settled().await;

    let before = fixture.checkouts();
    let res = fixture.client.get("/api/ants/latest-ants").send().await;
    assert_eq!(res.status(), StatusCode::OK);
    fixture.settled().await;

    assert_eq!(fixture.checkouts() - before, 1);
    let body: LatestAntsResponse = res.json().await;
    assert!(!body.ants.is_empty());
    assert!(body.ants.iter().all(|a| matches!(
        &a.status,
        AntStatus::Released(r)
            if r.release_number == body.release && r.created_at.timestamp() == body.date.timestamp()
    )));
}
