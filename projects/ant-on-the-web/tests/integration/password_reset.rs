use std::any::Any;

use ant_library_test::axum_test_client::TestResponse;
use ant_on_the_web::{
    two_factor::VerificationMethod,
    users::{
        AddEmailRequest, LoginRequest, PasswordRequest, PasswordResetCodeRequest,
        PasswordResetSecretRequest, PasswordResetSecretResponse, VerificationSubmission,
    },
};
use http::StatusCode;
use serde_json::json;
use tracing_test::traced_test;

use crate::{
    fixture::{get_auth_cookie, FixtureOptions, TestFixture, TestSmsSender},
    fixture_email::TestEmailSender,
};

fn emails(fixture: &TestFixture) -> &TestEmailSender {
    let sender = fixture.state.email.as_ref() as &dyn Any;
    sender.downcast_ref::<TestEmailSender>().unwrap()
}

fn texts(fixture: &TestFixture) -> &TestSmsSender {
    let sender = fixture.state.sms.as_ref() as &dyn Any;
    sender.downcast_ref::<TestSmsSender>().unwrap()
}

async fn request_code(fixture: &TestFixture, method: VerificationMethod) -> TestResponse {
    fixture
        .client
        .post("/api/users/password-reset-code")
        .json(&PasswordResetCodeRequest { method })
        .send()
        .await
}

async fn request_secret(fixture: &TestFixture, method: VerificationSubmission) -> TestResponse {
    fixture
        .client
        .post("/api/users/password-reset-secret")
        .json(&PasswordResetSecretRequest { method })
        .send()
        .await
}

/// Steps 1 and 2 by the fixture user's verified email, returning the secret.
async fn secret_by_email(fixture: &TestFixture) -> String {
    let res = request_code(
        fixture,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    let res = request_secret(
        fixture,
        VerificationSubmission::Email {
            email: "email@domain.com".to_string(),
            otp: emails(fixture).last_otp().await,
        },
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    let res: PasswordResetSecretResponse = res.json().await;
    res.secret
}

async fn set_password(fixture: &TestFixture, secret: &str) -> TestResponse {
    let req = PasswordRequest {
        password1: "ant-password1".to_string(),
        password2: "ant-password1".to_string(),
        secret: secret.to_string(),
    };

    fixture
        .client
        .post("/api/users/password")
        .json(&req)
        .send()
        .await
}

#[tokio::test]
#[traced_test]
async fn users_password_reset_code_returns_400_invalid_phone_number() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = request_code(
        &fixture,
        VerificationMethod::Phone("not a phone number".to_string()),
    )
    .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[traced_test]
async fn users_password_reset_code_returns_400_invalid_email() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = request_code(
        &fixture,
        VerificationMethod::Email("not an email".to_string()),
    )
    .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

/// The answer is the same whether or not anyone has the contact, so it never says who's a user.
#[tokio::test]
#[traced_test]
async fn users_password_reset_code_returns_200_sends_nothing_to_unknown_email() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = request_code(
        &fixture,
        VerificationMethod::Email("nobody@domain.com".to_string()),
    )
    .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(emails(&fixture).all_msgs().await.len(), 0);
}

#[tokio::test]
#[traced_test]
async fn users_password_reset_code_returns_200_sends_nothing_to_unknown_phone_number() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = request_code(
        &fixture,
        VerificationMethod::Phone("+12223334444".to_string()),
    )
    .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(texts(&fixture).all_msgs().await.len(), 0);
}

#[tokio::test]
#[traced_test]
async fn users_password_reset_code_returns_200_sends_email_to_verified_email() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = request_code(
        &fixture,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;

    assert_eq!(res.status(), StatusCode::OK);

    let msgs = emails(&fixture).all_msgs().await;
    assert_eq!(msgs.len(), 2); // one for signup's two-factor, one just now
    let msg = msgs.last().unwrap();
    assert_eq!(msg.recipient, "email@domain.com");
    assert_eq!(msg.subject, "your password reset code");
    assert_eq!(
        msg.content,
        format!(
            "hello,

someone asked to reset your typesofants.org password. your one-time code is: {}

if you did not ask for this, you can ignore this email, your password has not changed.

with love,
    the typesofants.org team",
            emails(&fixture).last_otp().await
        )
    );
}

#[tokio::test]
#[traced_test]
async fn users_password_reset_code_returns_200_sends_text_to_verified_phone_number() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = request_code(
        &fixture,
        VerificationMethod::Phone("+1 (111) 222-3333".to_string()),
    )
    .await;

    assert_eq!(res.status(), StatusCode::OK);

    let msgs = texts(&fixture).all_msgs().await;
    assert_eq!(msgs.len(), 2); // one for signup's two-factor, one just now
    let msg = msgs.last().unwrap();
    assert_eq!(msg.to_phone, "+11112223333");
    assert_eq!(
        msg.content,
        format!(
            "[typesofants.org] your password reset code is: {}",
            texts(&fixture).last_otp().await
        )
    );
}

/// The newsletter adds an email without a code, so nobody proved they read it.
#[tokio::test]
#[traced_test]
async fn users_password_reset_code_returns_200_sends_nothing_to_unverified_email() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let res = fixture
            .client
            .post("/api/users/subscribe-newsletter")
            .header("Cookie", &cookie)
            .json(&json!({ "email": "newsletter@domain.com" }))
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    let res = request_code(
        &fixture,
        VerificationMethod::Email("newsletter@domain.com".to_string()),
    )
    .await;

    assert_eq!(res.status(), StatusCode::OK);
    assert!(emails(&fixture)
        .all_msgs()
        .await
        .iter()
        .all(|m| m.recipient != "newsletter@domain.com"));
}

#[tokio::test]
#[traced_test]
async fn users_password_reset_secret_returns_200_email_code() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let secret = secret_by_email(&fixture).await;

    assert!(secret.contains(".")); // some valid jwt
}

#[tokio::test]
#[traced_test]
async fn users_password_reset_secret_returns_200_phone_number_code() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = request_code(
        &fixture,
        VerificationMethod::Phone("+1 (111) 222-3333".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    let res = request_secret(
        &fixture,
        VerificationSubmission::Phone {
            phone_number: "+1 (111) 222-3333".to_string(),
            otp: texts(&fixture).last_otp().await,
        },
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    let res: PasswordResetSecretResponse = res.json().await;
    assert!(res.secret.contains(".")); // some valid jwt
}

#[tokio::test]
#[traced_test]
async fn users_password_reset_secret_returns_400_wrong_code() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = request_code(
        &fixture,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    let res = request_secret(
        &fixture,
        VerificationSubmission::Email {
            email: "email@domain.com".to_string(),
            otp: "ant-wrong".to_string(),
        },
    )
    .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

/// After five wrong codes the right one stops working too, so a code can't be guessed.
#[tokio::test]
#[traced_test]
async fn users_password_reset_secret_returns_400_after_too_many_wrong_codes() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = request_code(
        &fixture,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    for _ in 0..5 {
        let res = request_secret(
            &fixture,
            VerificationSubmission::Email {
                email: "email@domain.com".to_string(),
                otp: "ant-wrong".to_string(),
            },
        )
        .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    let res = request_secret(
        &fixture,
        VerificationSubmission::Email {
            email: "email@domain.com".to_string(),
            otp: emails(&fixture).last_otp().await,
        },
    )
    .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[traced_test]
async fn users_password_reset_secret_returns_400_code_used_twice() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    secret_by_email(&fixture).await;

    let res = request_secret(
        &fixture,
        VerificationSubmission::Email {
            email: "email@domain.com".to_string(),
            otp: emails(&fixture).last_otp().await,
        },
    )
    .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

/// A code sent for two-factor was already used to log in, and doesn't reset a password.
#[tokio::test]
#[traced_test]
async fn users_password_reset_secret_returns_400_two_factor_code() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = request_secret(
        &fixture,
        VerificationSubmission::Email {
            email: "email@domain.com".to_string(),
            otp: emails(&fixture).last_otp().await,
        },
    )
    .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[traced_test]
async fn users_password_returns_400_passwords_differ() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let req = PasswordRequest {
        password1: "ant-password1".to_string(),
        password2: "ant-password2".to_string(),
        secret: "".to_string(),
    };

    let res = fixture
        .client
        .post("/api/users/password")
        .json(&req)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[traced_test]
async fn users_password_returns_400_invalid_password() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    for (password1, password2) in [
        ("", "ant-password2"),
        ("ant-password1", ""),
        ("pass", "pass"),
    ] {
        let req = PasswordRequest {
            password1: password1.to_string(),
            password2: password2.to_string(),
            secret: "".to_string(),
        };

        let res = fixture
            .client
            .post("/api/users/password")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
#[traced_test]
async fn users_password_returns_401_tampered_secret() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = set_password(&fixture, "something that is not a valid jwt").await;

    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn users_password_returns_200_resets_password() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let secret = secret_by_email(&fixture).await;
    let res = set_password(&fixture, &secret).await;
    assert_eq!(res.status(), StatusCode::OK);

    let req = LoginRequest {
        method: ant_on_the_web::users::LoginMethod::Username("user".to_string()),
        password: "ant-password1".to_string(),
    };

    let res = fixture
        .client
        .post("/api/users/login")
        .json(&req)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
}

/// The user proved a verified contact and knows the new password, what login and two-factor
/// prove, so they're logged in.
#[tokio::test]
#[traced_test]
async fn users_password_returns_200_sets_auth_cookie() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let secret = secret_by_email(&fixture).await;
    let res = set_password(&fixture, &secret).await;
    assert_eq!(res.status(), StatusCode::OK);

    let cookie = get_auth_cookie(res.headers());
    let res = fixture
        .client
        .get("/api/users/user")
        .header("Cookie", &cookie)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
#[traced_test]
async fn users_password_returns_401_secret_used_twice() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let secret = secret_by_email(&fixture).await;
    let res = set_password(&fixture, &secret).await;
    assert_eq!(res.status(), StatusCode::OK);

    let res = set_password(&fixture, &secret).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn users_password_returns_200_logged_in_without_secret() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = PasswordRequest {
            password1: "ant-password1".to_string(),
            password2: "ant-password1".to_string(),
            secret: "".to_string(),
        };

        let res = fixture
            .client
            .post("/api/users/password")
            .json(&req)
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    let req = LoginRequest {
        method: ant_on_the_web::users::LoginMethod::Username("user".to_string()),
        password: "ant-password1".to_string(),
    };

    let res = fixture
        .client
        .post("/api/users/login")
        .json(&req)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
}

/// A reset secret is signed with the auth cookie's key, and isn't a session of any kind.
#[tokio::test]
#[traced_test]
async fn users_email_returns_401_password_reset_secret_as_cookie() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let secret = secret_by_email(&fixture).await;

    let req = AddEmailRequest {
        email: "email@domain.com".to_string(),
        force_send: true,
    };

    let res = fixture
        .client
        .post("/api/users/email")
        .header("Cookie", &format!("typesofants_auth={secret}"))
        .json(&req)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

/// A code sent to an email the user is still adding proves nothing about their account yet.
#[tokio::test]
#[traced_test]
async fn users_password_reset_secret_returns_400_email_not_yet_added() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    {
        let req = AddEmailRequest {
            email: "new@domain.com".to_string(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/email")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    let res = request_secret(
        &fixture,
        VerificationSubmission::Email {
            email: "new@domain.com".to_string(),
            otp: emails(&fixture).last_otp().await,
        },
    )
    .await;

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}
