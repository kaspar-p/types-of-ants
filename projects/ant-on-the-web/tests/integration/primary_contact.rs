//! The primary contact: the one verified email or phone number two-factor sends its code to
//! without being told where, so logging in asks for nothing but the code.

use std::any::Any;

use ant_library_test::axum_test_client::TestResponse;
use ant_on_the_web::{
    two_factor::{MaskedContact, VerificationMethod},
    users::{
        GetUserResponse, LoginMethod, LoginRequest, PrimaryContactRequest, RemoveContactRequest,
        TwoFactorCodeResponse, VerificationAttemptRequest, VerificationSubmission,
    },
};
use http::StatusCode;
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

async fn get_user(fixture: &TestFixture, cookie: &str) -> GetUserResponse {
    let res = fixture
        .client
        .get("/api/users/user")
        .header("Cookie", cookie)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
    res.json().await
}

/// The password alone, the cookie two-factor starts from.
async fn log_in(fixture: &TestFixture) -> String {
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
    get_auth_cookie(res.headers())
}

async fn set_primary(
    fixture: &TestFixture,
    cookie: &str,
    method: VerificationMethod,
) -> TestResponse {
    fixture
        .client
        .post("/api/users/primary-contact")
        .header("Cookie", cookie)
        .json(&PrimaryContactRequest { method })
        .send()
        .await
}

async fn two_factor_code(fixture: &TestFixture, cookie: &str) -> TestResponse {
    fixture
        .client
        .post("/api/users/two-factor-code")
        .header("Cookie", cookie)
        .send()
        .await
}

async fn verify_primary(fixture: &TestFixture, cookie: &str, otp: String) -> TestResponse {
    fixture
        .client
        .post("/api/users/verification-attempt")
        .header("Cookie", cookie)
        .json(&VerificationAttemptRequest {
            method: VerificationSubmission::Primary { otp },
        })
        .send()
        .await
}

/// with_auth verifies its phone number, then its email.
#[tokio::test]
#[traced_test]
async fn users_user_returns_200_first_verified_contact_is_primary() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let user = get_user(&fixture, &cookie).await.user;
    assert_eq!(
        user.primary_contact,
        Some(VerificationMethod::Phone("+11112223333".to_string()))
    );
}

#[tokio::test]
#[traced_test]
async fn users_user_returns_200_no_primary_without_contacts() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;
    let user = fixture
        .state
        .dao
        .users
        .create_user(
            "user".to_string(),
            "my-ant-password".to_string(),
            "user".to_string(),
        )
        .await
        .unwrap();

    assert_eq!(user.primary_contact, None);
}

#[tokio::test]
#[traced_test]
async fn users_primary_contact_returns_200_changes_primary() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = set_primary(
        &fixture,
        &cookie,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    let user = get_user(&fixture, &cookie).await.user;
    assert_eq!(
        user.primary_contact,
        Some(VerificationMethod::Email("email@domain.com".to_string()))
    );
}

/// A number however it's typed is the one on the account.
#[tokio::test]
#[traced_test]
async fn users_primary_contact_returns_200_phone_number_as_typed() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;
    set_primary(
        &fixture,
        &cookie,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;

    let res = set_primary(
        &fixture,
        &cookie,
        VerificationMethod::Phone("+1 111.222.3333".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    let user = get_user(&fixture, &cookie).await.user;
    assert_eq!(
        user.primary_contact,
        Some(VerificationMethod::Phone("+11112223333".to_string()))
    );
}

#[tokio::test]
#[traced_test]
async fn users_primary_contact_returns_400_not_on_account() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = set_primary(
        &fixture,
        &cookie,
        VerificationMethod::Email("someone.else@domain.com".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let user = get_user(&fixture, &cookie).await.user;
    assert_eq!(
        user.primary_contact,
        Some(VerificationMethod::Phone("+11112223333".to_string()))
    );
}

#[tokio::test]
#[traced_test]
async fn users_primary_contact_returns_400_invalid_email() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = set_primary(
        &fixture,
        &cookie,
        VerificationMethod::Email("not an email".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

/// Only a login past two-factor chooses where the next one's code goes.
#[tokio::test]
#[traced_test]
async fn users_primary_contact_returns_401_weak_auth() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;
    let weak_cookie = log_in(&fixture).await;

    let res = set_primary(
        &fixture,
        &weak_cookie,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

/// The account always has a primary while it has a verified contact.
#[tokio::test]
#[traced_test]
async fn users_remove_contact_returns_200_primary_moves_to_another_contact() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = fixture
        .client
        .post("/api/users/remove-contact")
        .header("Cookie", &cookie)
        .json(&RemoveContactRequest {
            method: VerificationMethod::Phone("+11112223333".to_string()),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let user = get_user(&fixture, &cookie).await.user;
    assert_eq!(
        user.primary_contact,
        Some(VerificationMethod::Email("email@domain.com".to_string()))
    );
}

#[tokio::test]
#[traced_test]
async fn users_two_factor_code_returns_200_texts_primary_phone_number() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;
    let weak_cookie = log_in(&fixture).await;
    let texts_before = texts(&fixture).all_msgs().await.len();

    let res = two_factor_code(&fixture, &weak_cookie).await;
    assert_eq!(res.status(), StatusCode::OK);
    let body: TwoFactorCodeResponse = res.json().await;
    assert_eq!(
        body.sent_to,
        Some(MaskedContact::Phone {
            last_digits: "3333".to_string()
        })
    );

    let msgs = texts(&fixture).all_msgs().await;
    assert_eq!(msgs.len(), texts_before + 1);
    assert_eq!(msgs.last().unwrap().to_phone, "+11112223333");
}

/// Someone with only the password learns where the code went, not the whole address.
#[tokio::test]
#[traced_test]
async fn users_two_factor_code_returns_200_emails_primary_email_masked() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;
    set_primary(
        &fixture,
        &cookie,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;
    let weak_cookie = log_in(&fixture).await;

    let res = two_factor_code(&fixture, &weak_cookie).await;
    assert_eq!(res.status(), StatusCode::OK);
    let body: TwoFactorCodeResponse = res.json().await;
    assert_eq!(
        body.sent_to,
        Some(MaskedContact::Email {
            masked: "e\u{2022}\u{2022}\u{2022}@domain.com".to_string()
        })
    );

    let msgs = emails(&fixture).all_msgs().await;
    assert_eq!(msgs.last().unwrap().recipient, "email@domain.com");
}

/// A new account has no contact yet: two-factor asks for one.
#[tokio::test]
#[traced_test]
async fn users_two_factor_code_returns_200_sends_nothing_without_primary() {
    let (fixture, weak_cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    let res = two_factor_code(&fixture, &weak_cookie).await;
    assert_eq!(res.status(), StatusCode::OK);
    let body: TwoFactorCodeResponse = res.json().await;
    assert_eq!(body.sent_to, None);

    assert!(texts(&fixture).all_msgs().await.is_empty());
    assert!(emails(&fixture).all_msgs().await.is_empty());
}

#[tokio::test]
#[traced_test]
async fn users_two_factor_code_returns_401_unauthenticated() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let res = two_factor_code(&fixture, "typesofants_auth=other").await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_200_primary_code_logs_in() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;
    let weak_cookie = log_in(&fixture).await;
    two_factor_code(&fixture, &weak_cookie).await;

    let otp = texts(&fixture).last_otp().await;
    let res = verify_primary(&fixture, &weak_cookie, otp).await;
    assert_eq!(res.status(), StatusCode::OK);

    let cookie = get_auth_cookie(res.headers());
    get_user(&fixture, &cookie).await;
}

#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_400_primary_wrong_code() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;
    let weak_cookie = log_in(&fixture).await;
    two_factor_code(&fixture, &weak_cookie).await;

    let res = verify_primary(&fixture, &weak_cookie, "ant-wrong".to_string()).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_400_primary_without_primary() {
    let (fixture, weak_cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    let res = verify_primary(&fixture, &weak_cookie, "ant-abcde".to_string()).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}
