use std::any::Any;

use crate::{
    fixture::{get_auth_cookie, FixtureOptions, TestFixture, TestSmsSender},
    fixture_email::TestEmailSender,
    fixture_sms::first_otp,
};
use http::StatusCode;
use serde_json::json;
use serde_json_assert::assert_json_eq;
use tracing_test::traced_test;

use ant_on_the_web::{
    err::ValidationError,
    users::{
        AddEmailRequest, AddPhoneNumberRequest, AddPhoneNumberResponse, AddResolution,
        ChangeUsernameRequest, EmailRequest, GetUserResponse, LoginMethod, LoginRequest,
        LoginResponse, SignupRequest, VerificationAttemptRequest, VerificationSubmission,
    },
};

#[tokio::test]
async fn users_signup_returns_400_if_not_json() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = fixture
        .client
        .post("/api/users/signup")
        .header("Content-Type", mime::TEXT.as_str())
        .body("text here")
        .send()
        .await;

    assert!(res.status().is_client_error());
}

#[tokio::test]
async fn users_signup_returns_400_if_username_invalid() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = SignupRequest {
            username: "".to_string(),
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let j: ValidationError = res.json().await;
        let err = j.errors.first().unwrap();
        assert_eq!(err.field.clone().unwrap(), "username");
        assert_eq!(err.msg, "Field must be between 3 and 16 characters.");
    }

    {
        let req = SignupRequest {
            username: "reallylongusernamethatbreaksthevalidationcode".to_string(),
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let j: ValidationError = res.json().await;
        let err = j.errors.first().unwrap();
        assert_eq!(err.field.clone().unwrap(), "username");
        assert_eq!(err.msg, "Field must be between 3 and 16 characters.");
    }

    {
        let req = SignupRequest {
            username: "-_*090][]".to_string(),
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let j: ValidationError = res.json().await;
        let err = j.errors.first().unwrap();
        assert_eq!(err.field.clone().unwrap(), "username");
        assert_eq!(
            err.msg,
            "Field must contain only lowercase characters (a-z) and numbers (0-9)."
        );
    }
}

#[tokio::test]
async fn users_phone_number_returns_4xx_if_not_authenticated() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = AddPhoneNumberRequest {
            phone_number: "not a phone number".to_string(),
            force_send: true,
        };
        let res = fixture
            .client
            .post("/api/users/phone-number")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    {
        let req = AddPhoneNumberRequest {
            phone_number: "not a phone number".to_string(),
            force_send: true,
        };
        let res = fixture
            .client
            .post("/api/users/phone-number")
            .json(&req)
            .header("Cookie", "typesofants_auth=wrong")
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn users_phone_number_returns_400_if_invalid() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    let req = AddPhoneNumberRequest {
        phone_number: "not a phone number".to_string(),
        force_send: true,
    };
    let res = fixture
        .client
        .post("/api/users/phone-number")
        .json(&req)
        .header("Cookie", &cookie)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let j: ValidationError = res.json().await;
    let err = j.errors.first().unwrap();
    assert_eq!(err.field.clone().unwrap(), "phoneNumber");
    assert_eq!(err.msg, "Field invalid.");
}

/// Signs up and logs in a second user, "other", returning their weak cookie.
async fn other_user(fixture: &TestFixture) -> String {
    let res = fixture
        .client
        .post("/api/users/signup")
        .json(&SignupRequest {
            username: "other".to_string(),
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let res = fixture
        .client
        .post("/api/users/login")
        .json(&LoginRequest {
            method: LoginMethod::Username("other".to_string()),
            password: "my-ant-password".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    get_auth_cookie(res.headers())
}

/// A second user, "other", who verified the phone number at signup.
async fn other_user_with_phone_number(fixture: &TestFixture, phone_number: &str) {
    let cookie = other_user(fixture).await;

    let res = fixture
        .client
        .post("/api/users/phone-number")
        .header("Cookie", &cookie)
        .json(&AddPhoneNumberRequest {
            phone_number: phone_number.to_string(),
            force_send: true,
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let sms = fixture.state.sms.as_ref() as &dyn Any;
    let otp = sms
        .downcast_ref::<TestSmsSender>()
        .unwrap()
        .last_otp()
        .await;
    let res = fixture
        .client
        .post("/api/users/verification-attempt")
        .header("Cookie", &cookie)
        .json(&VerificationAttemptRequest {
            method: VerificationSubmission::Phone {
                phone_number: phone_number.to_string(),
                otp,
            },
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
}

/// A second user, "other", who verified the email at signup.
async fn other_user_with_email(fixture: &TestFixture, email: &str) {
    let cookie = other_user(fixture).await;

    let res = fixture
        .client
        .post("/api/users/email")
        .header("Cookie", &cookie)
        .json(&AddEmailRequest {
            email: email.to_string(),
            force_send: true,
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let emails = fixture.state.email.as_ref() as &dyn Any;
    let otp = emails
        .downcast_ref::<TestEmailSender>()
        .unwrap()
        .last_otp()
        .await;
    let res = fixture
        .client
        .post("/api/users/verification-attempt")
        .header("Cookie", &cookie)
        .json(&VerificationAttemptRequest {
            method: VerificationSubmission::Email {
                email: email.to_string(),
                otp,
            },
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
#[traced_test]
async fn users_phone_number_returns_409_if_already_taken() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;
    other_user_with_phone_number(&fixture, "+1 (222) 333-4444").await;

    {
        let req = AddPhoneNumberRequest {
            phone_number: "+1 (222) 333-4444".to_string(),
            force_send: true,
        };
        let res = fixture
            .client
            .post("/api/users/phone-number")
            .json(&req)
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::CONFLICT);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "ConflictError",
                "msg": "Phone number already exists."
            })
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_phone_number_returns_200_if_already_added() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let phone = "+1 (111) 222-3333".to_string();
    {
        let req = AddPhoneNumberRequest {
            phone_number: phone.clone(),
            force_send: true,
        };
        let res = fixture
            .client
            .post("/api/users/phone-number")
            .json(&req)
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let res: AddPhoneNumberResponse = res.json().await;
        assert_eq!(res.resolution, AddResolution::AlreadyAdded);
    }
}

#[tokio::test]
async fn users_email_returns_4xx_if_not_authenticated() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = AddEmailRequest {
            email: "email@domain.com".to_string(),
            force_send: true,
        };
        let res = fixture
            .client
            .post("/api/users/email")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    {
        let req = AddEmailRequest {
            email: "email@domain.com".to_string(),
            force_send: true,
        };
        let res = fixture
            .client
            .post("/api/users/email")
            .json(&req)
            .header("Cookie", "typesofants_auth=wrong")
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn users_email_returns_400_if_invalid() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    let req = AddEmailRequest {
        email: "not a valid email".to_string(),
        force_send: true,
    };
    let res = fixture
        .client
        .post("/api/users/email")
        .json(&req)
        .header("Cookie", &cookie)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let j: ValidationError = res.json().await;
    let err = j.errors.first().unwrap();
    assert_eq!(err.field.clone().unwrap(), "email");
    assert_eq!(err.msg, "Field invalid.");
}

#[tokio::test]
#[traced_test]
async fn users_email_returns_409_if_already_taken() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;
    other_user_with_email(&fixture, "other@domain.com").await;

    {
        let req = AddEmailRequest {
            email: "other@domain.com".to_string(),
            force_send: true,
        };
        let res = fixture
            .client
            .post("/api/users/email")
            .json(&req)
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::CONFLICT);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "ConflictError",
                "msg": "Email already exists."
            })
        );
    }
}

#[tokio::test]
async fn users_signup_returns_400_with_multiple_errors() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = SignupRequest {
            username: "BAD__CHARACTERS__ERROR__AND__TOO_LONG".to_string(),
            password: "my-password".to_string(),
            password2: "my-password".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let j: ValidationError = res.json().await;

        let e_password = j
            .errors
            .iter()
            .find(|f| f.field.clone().unwrap() == "password")
            .unwrap();
        assert_eq!(e_password.field.clone().unwrap(), "password");
        assert_eq!(
            e_password.msg,
            "Field must contain the word 'ant'. Please do not reuse a password from another \
             place, you are typing this into a website called typesofants.org, be a little silly."
        );

        let e_username_len = j
            .errors
            .iter()
            .find(|f| f.field.clone().unwrap() == "username" && f.msg.contains("between"))
            .unwrap();
        assert_eq!(e_username_len.field.clone().unwrap(), "username");
        assert_eq!(
            e_username_len.msg,
            "Field must be between 3 and 16 characters."
        );

        let e_username_chars = j
            .errors
            .iter()
            .find(|f| f.field.clone().unwrap() == "username" && f.msg.contains("contain"))
            .unwrap();
        assert_eq!(e_username_chars.field.clone().unwrap(), "username");
        assert_eq!(
            e_username_chars.msg,
            "Field must contain only lowercase characters (a-z) and numbers (0-9)."
        );

        assert_eq!(j.errors.len(), 3);
    }
}

#[tokio::test]
async fn users_signup_returns_400_if_password_invalid() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = SignupRequest {
            username: "user".to_string(),
            password: "my-password".to_string(),
            password2: "my-password".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let j: ValidationError = res.json().await;
        let err = j.errors.first().unwrap();

        assert_eq!(err.field.clone().unwrap(), "password");
        assert_eq!(
            err.msg,
            "Field must contain the word 'ant'. Please do not reuse a password from another \
             place, you are typing this into a website called typesofants.org, be a little silly."
        );
    }

    {
        let req = SignupRequest {
            username: "user".to_string(),
            password: "1234567".to_string(),
            password2: "1234567".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let j: ValidationError = res.json().await;
        let err = j.errors.first().unwrap();
        assert_eq!(err.field.clone().unwrap(), "password");
        assert_eq!(err.msg, "Field must be between 8 and 64 characters.");
    }

    {
        let req = SignupRequest {
            username: "user".to_string(),
            password: "four".repeat(100).to_string(),
            password2: "four".repeat(100).to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let j: ValidationError = res.json().await;
        let err = j.errors.first().unwrap();
        assert_eq!(err.field.clone().unwrap(), "password");
        assert_eq!(err.msg, "Field must be between 8 and 64 characters.");
    }

    {
        let req = SignupRequest {
            username: "user".to_string(),
            password: "ant-something".to_string(),
            password2: "ant-different".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let j: ValidationError = res.json().await;
        let err = j.errors.first().unwrap();
        assert_eq!(err.field.clone().unwrap(), "password");
        assert_eq!(err.msg, "Passwords must match.");

        assert_eq!(
            serde_json::to_string(&j).unwrap(),
            json!({
                "__type": "ValidationError",
                "errors": [
                    { "field": "password", "msg": "Passwords must match." }
                ]
            })
            .to_string()
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_signup_returns_409_if_user_already_exists() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = SignupRequest {
            username: "nobody".to_string(), // existing username
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::CONFLICT);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "ConflictError",
                "msg": "User already exists."
            })
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_signup_succeeds() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = SignupRequest {
            username: "user".to_string(),
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let cookie = get_auth_cookie(res.headers());
        assert!(cookie.contains("typesofants_auth="));
        assert!(cookie.contains("HttpOnly"));
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({ "__type": "SignupResponse" })
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_signup_returns_409_if_user_already_signed_up() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = SignupRequest {
            username: "user".to_string(),
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({ "__type": "SignupResponse" })
        );
    }

    {
        let req = SignupRequest {
            username: "user".to_string(),
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::CONFLICT);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "ConflictError",
                "msg": "User already exists."
            })
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_login_returns_401_if_no_corresponding_user() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    // Username
    {
        let req = LoginRequest {
            method: LoginMethod::Username("someuser".to_string()),
            password: "somepassword".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/login")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "AccessDenied"
            })
        );
    }

    // Phone
    {
        let req = LoginRequest {
            method: LoginMethod::Phone("+2 (444) 222-3232".to_string()),
            password: "somepassword".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/login")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "AccessDenied"
            })
        );
    }

    // Email
    {
        let req = LoginRequest {
            method: LoginMethod::Email("some@email.ca".to_string()),
            password: "somepassword".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/login")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "AccessDenied"
            })
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_logout_returns_4xx_if_not_authenticated() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let res = fixture.client.post("/api/users/logout").send().await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "ValidationError",
                "errors": [{ "msg": "Invalid authorization token." }]
            })
        );
    }

    {
        let res = fixture
            .client
            .post("/api/users/logout")
            .header("Cookie", "typesofants_auth=abc")
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({ "__type": "AccessDenied" })
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_logout_returns_200_if_authenticated() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let res = fixture
            .client
            .post("/api/users/logout")
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let expiration_cookie = get_auth_cookie(res.headers());

        assert!(expiration_cookie.contains("typesofants_auth=;"));
        assert!(expiration_cookie.contains("HttpOnly"));
        assert!(expiration_cookie.contains("SameSite"));

        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({ "__type": "LogoutResponse" })
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_login_returns_401_if_wrong_fields() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = SignupRequest {
            username: "user".to_string(),
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({ "__type": "SignupResponse" })
        );
    }

    // Right password, wrong username.
    {
        let req = LoginRequest {
            method: LoginMethod::Username("username".to_string()),
            password: "my-ant-password".to_string(),
        };

        let res = fixture
            .client
            .post("/api/users/login")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "AccessDenied"
            })
        );
    }

    // Right password, wrong phone number.
    {
        let req = LoginRequest {
            method: LoginMethod::Phone("+2 (444) 111-2222".to_string()),
            password: "my-ant-password".to_string(),
        };

        let res = fixture
            .client
            .post("/api/users/login")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "AccessDenied"
            })
        );
    }

    // Right password, wrong email.
    {
        let req = LoginRequest {
            method: LoginMethod::Email("user@domain.ca".to_string()),
            password: "my-ant-password".to_string(),
        };

        let res = fixture
            .client
            .post("/api/users/login")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "AccessDenied"
            })
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_login_returns_200_with_cookie_headers() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = SignupRequest {
            username: "user".to_string(),
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({ "__type": "SignupResponse" })
        );
    }

    // Login includes Set-Cookie header with the right properties.
    {
        let req = LoginRequest {
            method: LoginMethod::Username("user".to_string()),
            password: "my-ant-password".to_string(),
        };

        let res = fixture
            .client
            .post("/api/users/login")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let cookie = get_auth_cookie(res.headers());
        assert!(cookie.contains("typesofants_auth="));
        assert!(cookie.contains("HttpOnly"));
    }
}

/// A browser sends a Lax cookie when a link on another site, like kasparpoland.com, opens
/// typesofants.org, so the visitor arrives logged in. A Strict one isn't sent until a reload.
/// Another site's POSTs, fetches and iframes still go without it.
/// A browser can hold an auth cookie that no longer verifies, like one signed with a key since
/// replaced. Logging in again replaces it.
#[tokio::test]
#[traced_test]
async fn users_login_returns_200_auth_cookie_not_verified() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let res = fixture
        .client
        .post("/api/users/signup")
        .json(&SignupRequest {
            username: "user".to_string(),
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let res = fixture
        .client
        .post("/api/users/login")
        .header("Cookie", "typesofants_auth=blahblahblah")
        .json(&LoginRequest {
            method: LoginMethod::Username("user".to_string()),
            password: "my-ant-password".to_string(),
        })
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert!(get_auth_cookie(res.headers()).contains("typesofants_auth="));
}

#[tokio::test]
#[traced_test]
async fn users_login_returns_200_cookie_sent_on_links_from_other_sites() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let res = fixture
        .client
        .post("/api/users/signup")
        .json(&SignupRequest {
            username: "user".to_string(),
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let res = fixture
        .client
        .post("/api/users/login")
        .json(&LoginRequest {
            method: LoginMethod::Username("user".to_string()),
            password: "my-ant-password".to_string(),
        })
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    let cookie = get_auth_cookie(res.headers());
    assert!(cookie.contains("SameSite=Lax"), "{cookie}");
}

// TODO: support email 2fa and signup
// #[tokio::test]
// #[traced_test]
// async fn users_login_returns_200_if_user_fully_verified_by_email() {

// }

#[tokio::test]
#[traced_test]
async fn users_login_returns_200_if_user_fully_verified_by_phone() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    // Signup (happened long time ago, just setup)
    let user = "user".to_string();
    let pw = "my-ant-password".to_string();
    let phone = "+1 (111) 222-3333".to_string();
    {
        let weak_cookie = {
            let req = SignupRequest {
                username: user.clone(),
                password: pw.clone(),
                password2: pw.clone(),
            };
            let res = fixture
                .client
                .post("/api/users/signup")
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
            assert_eq!(res.status(), StatusCode::OK);

            let cookie = get_auth_cookie(res.headers());
            assert_json_eq!(
                serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
                json!({ "__type": "SignupResponse" })
            );

            cookie
        };

        // 2fa handling
        {
            // Add phone number
            {
                let req = AddPhoneNumberRequest {
                    phone_number: phone.clone(),
                    force_send: true,
                };

                let res = fixture
                    .client
                    .post("/api/users/phone-number")
                    .json(&req)
                    .header("Cookie", &weak_cookie)
                    .send()
                    .await;

                assert_eq!(res.status(), StatusCode::OK);
            }

            // 2fa validate the phone number
            {
                let req = VerificationAttemptRequest {
                    method: VerificationSubmission::Phone {
                        phone_number: phone.clone(),
                        otp: first_otp(),
                    },
                };

                let res = fixture
                    .client
                    .post("/api/users/verification-attempt")
                    .header("Cookie", &weak_cookie)
                    .json(&req)
                    .send()
                    .await;

                assert_eq!(res.status(), StatusCode::OK);
            }
        }
    }

    // Login
    {
        // Login via username
        {
            let req = LoginRequest {
                method: LoginMethod::Username(user.clone()),
                password: pw.clone(),
            };

            let res = fixture
                .client
                .post("/api/users/login")
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
            let res: LoginResponse = res.json().await;
            assert!(res.access_token.contains(".")); // JWT standard mandates it
        }

        // TODO: Add email verification to allow email login
        // // Login via email
        // {
        //     let req = LoginRequest {
        //         method: LoginMethod::Email("email@domain.com".to_string()),
        //         password: "my-ant-password".to_string(),
        //     };

        //     let res = fixture
        //         .client
        //         .post("/api/users/login")
        //         .json(&req)
        //         .send()
        //         .await;

        //     assert_eq!(res.status(), StatusCode::OK);
        //     let res: LoginResponse = res.json().await;
        //     assert!(res.access_token.contains(".")); // JWT standard mandates it
        // }

        // Login via phone
        {
            let req = LoginRequest {
                method: LoginMethod::Phone(phone.clone()),
                password: pw.clone(),
            };

            let res = fixture
                .client
                .post("/api/users/login")
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
            let res: LoginResponse = res.json().await;
            assert!(res.access_token.contains(".")); // JWT standard mandates it
        }
    }
}

#[tokio::test]
#[traced_test]
async fn users_login_returns_200_phone_number_without_country_code() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    other_user_with_phone_number(&fixture, "+1 (222) 333-4444").await;

    for phone_number in ["222 333 4444", "(222) 333 4444", "(222) 333-4444"] {
        let res = fixture
            .client
            .post("/api/users/login")
            .json(&LoginRequest {
                method: LoginMethod::Phone(phone_number.to_string()),
                password: "my-ant-password".to_string(),
            })
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK, "{phone_number}");
    }
}

#[tokio::test]
#[traced_test]
async fn users_login_returns_200_if_user_never_verified_2fa() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    // Signup setup: long time ago
    {
        let req = SignupRequest {
            username: "user".to_string(),
            password: "my-ant-password".to_string(),
            password2: "my-ant-password".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/signup")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({ "__type": "SignupResponse" })
        );
    };

    // Login via username
    {
        let req = LoginRequest {
            method: LoginMethod::Username("user".to_string()),
            password: "my-ant-password".to_string(),
        };

        let res = fixture
            .client
            .post("/api/users/login")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let res: LoginResponse = res.json().await;
        assert!(res.access_token.contains(".")); // JWT standard mandates it
    }

    // TODO: Add email verification to allow email login
    // // Login via email
    // {
    //     let req = LoginRequest {
    //         method: LoginMethod::Email("email@domain.com".to_string()),
    //         password: "my-ant-password".to_string(),
    //     };

    //     let res = fixture
    //         .client
    //         .post("/api/users/login")
    //         .json(&req)
    //         .send()
    //         .await;

    //     assert_eq!(res.status(), StatusCode::OK);
    //     let res: LoginResponse = res.json().await;
    //     assert!(res.access_token.contains(".")); // JWT standard mandates it
    // }

    // // Login via phone
    // {
    //     let req = LoginRequest {
    //         method: LoginMethod::Phone(phone.clone()),
    //         password: "my-ant-password".to_string(),
    //     };

    //     let res = fixture
    //         .client
    //         .post("/api/users/login")
    //         .json(&req)
    //         .header("Cookie", &weak_cookie)
    //         .send()
    //         .await;

    //     assert_eq!(res.status(), StatusCode::OK);
    //     let res: LoginResponse = res.json().await;
    //     assert!(res.access_token.contains(".")); // JWT standard mandates it
    // }
}

#[tokio::test]
#[traced_test]
async fn users_user_returns_401_if_token_has_been_tampered_with() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    // Hit authenticated endpoint /users/user/{user_name}
    {
        let res = fixture
            .client
            .get("/api/users/user/nobody")
            .header("Cookie", "typesofants_auth=blahblahblah")
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "AccessDenied"
            })
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_user_returns_400_if_missing_token() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    // No Cookie header at all
    {
        let res = fixture.client.get("/api/users/user/nobody").send().await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "ValidationError",
                "errors": [
                    { "msg": "Invalid authorization token." }
                ]
            })
        );
    }

    // Not using the typesofants_auth name
    {
        let res = fixture
            .client
            .get("/api/users/user/nobody")
            .header("Cookie", "other_cookie=blahblahblah")
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "ValidationError",
                "errors": [
                    { "msg": "Invalid authorization token." }
                ]
            })
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_user_returns_200_if_authn_token_right() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    // Hit authenticated endpoint /users/user/{user_name}
    {
        let res = fixture
            .client
            .get("/api/users/user")
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let res: GetUserResponse = res.json().await;
        assert_eq!(res.user.emails.len(), 1);
        assert_eq!(res.user.phone_numbers.len(), 1);
        assert_eq!(res.user.username, "user");
        assert_ne!(res.user.password_hash, "my-ant-password");
    }
}

#[tokio::test]
#[traced_test]
async fn users_subscribe_newsletter_returns_400_if_malformed_email() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = EmailRequest {
            email: "blahblah".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/subscribe-newsletter")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let res: ValidationError = res.json().await;
        let v = res.errors.first().unwrap();
        assert_eq!(v.field.clone().unwrap(), "email");
        assert_eq!(v.msg, "Field invalid.");
    }
}

#[tokio::test]
#[traced_test]
async fn users_subscribe_newsletter_returns_409_if_email_already_registered() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = EmailRequest {
            email: "brand-new@domain.com".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/subscribe-newsletter")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    {
        let req = EmailRequest {
            email: "brand-new@domain.com".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/subscribe-newsletter")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::CONFLICT);
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({
                "__type": "ConflictError",
                "msg": "Already subscribed!"
            })
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_subscribe_newsletter_returns_200_for_unauthenticated_calls() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = EmailRequest {
            email: "some-new-email@domain.com".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/subscribe-newsletter")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }
}

#[tokio::test]
#[traced_test]
async fn users_subscribe_newsletter_returns_409_if_subscribed_while_logged_out() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = EmailRequest {
            email: "some-new-email@domain.com".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/subscribe-newsletter")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    {
        let req = EmailRequest {
            email: "some-new-email@domain.com".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/subscribe-newsletter")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::CONFLICT);
    }
}

#[tokio::test]
#[traced_test]
async fn users_username_returns_400_if_username_invalid() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = ChangeUsernameRequest {
            username: "some-new-username".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/username")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    {
        let req = ChangeUsernameRequest {
            username: "s".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/username")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    {
        let req = ChangeUsernameRequest {
            username:
                "usernameusernameusernameusernameusernameusernameusernameusernameusernameusername"
                    .to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/username")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
#[traced_test]
async fn users_username_returns_4xx_if_not_authenticated() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = ChangeUsernameRequest {
            username: "other".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/username")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    {
        let req = ChangeUsernameRequest {
            username: "other".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/username")
            .header("Cookie", "typesofants_auth=other")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
#[traced_test]
async fn users_username_returns_409_if_username_already_taken() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = ChangeUsernameRequest {
            username: "nobody".to_string(), // existing user
        };
        let res = fixture
            .client
            .post("/api/users/username")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::CONFLICT);
    }
}

#[tokio::test]
#[traced_test]
async fn users_username_returns_200_if_username_changed_successfully() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = ChangeUsernameRequest {
            username: "other".to_string(),
        };
        let res = fixture
            .client
            .post("/api/users/username")
            .json(&req)
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    {
        let res = fixture
            .client
            .get("/api/users/user")
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let body: GetUserResponse = res.json().await;

        assert_eq!(body.user.username, "other");
    }
}
