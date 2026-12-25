//! Adding and removing emails and phone numbers from the profile, where a contact is pending until
//! its code is entered.

use std::any::Any;

use ant_library_test::axum_test_client::TestResponse;
use ant_on_the_web::{
    two_factor::VerificationMethod,
    users::{
        AddEmailRequest, AddEmailResponse, AddPhoneNumberRequest, AddResolution, EmailRequest,
        GetUserResponse, PasswordResetCodeRequest, RemoveContactRequest,
        VerificationAttemptRequest, VerificationSubmission,
    },
};
use http::StatusCode;
use tracing_test::traced_test;

use crate::{
    fixture::{FixtureOptions, TestFixture, TestSmsSender},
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

async fn add_email(fixture: &TestFixture, cookie: &str, email: &str) -> TestResponse {
    fixture
        .client
        .post("/api/users/email")
        .header("Cookie", cookie)
        .json(&AddEmailRequest {
            email: email.to_string(),
            force_send: false,
        })
        .send()
        .await
}

async fn add_phone_number(fixture: &TestFixture, cookie: &str, phone_number: &str) -> TestResponse {
    fixture
        .client
        .post("/api/users/phone-number")
        .header("Cookie", cookie)
        .json(&AddPhoneNumberRequest {
            phone_number: phone_number.to_string(),
            force_send: false,
        })
        .send()
        .await
}

async fn verify_email(fixture: &TestFixture, cookie: &str, email: &str) -> TestResponse {
    fixture
        .client
        .post("/api/users/verification-attempt")
        .header("Cookie", cookie)
        .json(&VerificationAttemptRequest {
            method: VerificationSubmission::Email {
                email: email.to_string(),
                otp: emails(fixture).last_otp().await,
            },
        })
        .send()
        .await
}

async fn remove_contact(
    fixture: &TestFixture,
    cookie: &str,
    method: VerificationMethod,
) -> TestResponse {
    fixture
        .client
        .post("/api/users/remove-contact")
        .header("Cookie", cookie)
        .json(&RemoveContactRequest { method })
        .send()
        .await
}

/// The code says what it's for: someone adding the address to an account, not a login.
#[tokio::test]
#[traced_test]
async fn users_email_returns_200_add_contact_message() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = add_email(&fixture, &cookie, "new@domain.com").await;
    assert_eq!(res.status(), StatusCode::OK);

    let sent = emails(&fixture).all_msgs().await;
    let sent = sent.last().unwrap();
    assert_eq!(sent.recipient, "new@domain.com");
    assert_eq!(sent.subject, "add this email to typesofants.org");
    assert!(sent.content.contains("asked to add this email address"));
}

/// Logging in with a contact already on the account is two-factor, and says so.
#[tokio::test]
#[traced_test]
async fn users_email_returns_200_two_factor_message_at_signup() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    let res = add_email(&fixture, &cookie, "email@domain.com").await;
    assert_eq!(res.status(), StatusCode::OK);

    let sent = emails(&fixture).all_msgs().await;
    assert_eq!(sent.last().unwrap().subject, "your one-time code");
}

#[tokio::test]
#[traced_test]
async fn users_phone_number_returns_200_add_contact_message() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = add_phone_number(&fixture, &cookie, "+1 (222) 333-4444").await;
    assert_eq!(res.status(), StatusCode::OK);

    let sent = texts(&fixture).all_msgs().await;
    let sent = sent.last().unwrap();
    assert_eq!(sent.to_phone, "+12223334444");
    assert!(sent.content.contains("to add this phone number"));
}

/// A number without a country code is a US or Canadian one, however it's punctuated.
#[tokio::test]
#[traced_test]
async fn users_phone_number_returns_200_without_country_code() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    for phone_number in [
        "222 333 4444",
        "(222) 333 4444",
        "(222) 333-4444",
        "222-333-4444",
        "222.333.4444",
        "2223334444",
        "1 222 333 4444",
    ] {
        let res = add_phone_number(&fixture, &cookie, phone_number).await;
        assert_eq!(res.status(), StatusCode::OK, "{phone_number}");

        let user = get_user(&fixture, &cookie).await;
        assert_eq!(
            user.pending_phone_numbers,
            vec!["+12223334444".to_string()],
            "{phone_number}"
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_user_returns_200_lists_pending_email() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = add_email(&fixture, &cookie, "new@domain.com").await;
    assert_eq!(res.status(), StatusCode::OK);
    let res: AddEmailResponse = res.json().await;
    assert_eq!(res.resolution, AddResolution::Added);

    let user = get_user(&fixture, &cookie).await;
    assert_eq!(user.pending_emails, vec!["new@domain.com".to_string()]);
    assert!(!user.user.emails.contains(&"new@domain.com".to_string()));
}

#[tokio::test]
#[traced_test]
async fn users_user_returns_200_lists_pending_phone_number() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = add_phone_number(&fixture, &cookie, "+1 (222) 333-4444").await;
    assert_eq!(res.status(), StatusCode::OK);

    let user = get_user(&fixture, &cookie).await;
    assert_eq!(user.pending_phone_numbers, vec!["+12223334444".to_string()]);
    assert!(!user
        .user
        .phone_numbers
        .contains(&"+12223334444".to_string()));
}

/// The user's own contacts, verified, are never pending.
#[tokio::test]
#[traced_test]
async fn users_user_returns_200_no_pending_contacts() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let user = get_user(&fixture, &cookie).await;
    assert!(user.pending_emails.is_empty());
    assert!(user.pending_phone_numbers.is_empty());
}

#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_200_pending_email_joins_account() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    assert_eq!(
        add_email(&fixture, &cookie, "new@domain.com")
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        verify_email(&fixture, &cookie, "new@domain.com")
            .await
            .status(),
        StatusCode::OK
    );

    let user = get_user(&fixture, &cookie).await;
    assert!(user.user.emails.contains(&"new@domain.com".to_string()));
    assert!(user.pending_emails.is_empty());
}

#[tokio::test]
#[traced_test]
async fn users_remove_contact_returns_200_removes_email() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = remove_contact(
        &fixture,
        &cookie,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    let user = get_user(&fixture, &cookie).await;
    assert!(user.user.emails.is_empty());
    assert_eq!(user.user.phone_numbers, vec!["+11112223333".to_string()]);
}

#[tokio::test]
#[traced_test]
async fn users_remove_contact_returns_200_removes_phone_number() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = remove_contact(
        &fixture,
        &cookie,
        VerificationMethod::Phone("+1 (111) 222-3333".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    let user = get_user(&fixture, &cookie).await;
    assert!(user.user.phone_numbers.is_empty());
    assert_eq!(user.user.emails, vec!["email@domain.com".to_string()]);
}

/// Without a verified contact, a cookie from only the password could finish two-factor with any.
#[tokio::test]
#[traced_test]
async fn users_remove_contact_returns_400_last_verified_contact() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = remove_contact(
        &fixture,
        &cookie,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    let res = remove_contact(
        &fixture,
        &cookie,
        VerificationMethod::Phone("+11112223333".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let user = get_user(&fixture, &cookie).await;
    assert_eq!(user.user.phone_numbers, vec!["+11112223333".to_string()]);
}

#[tokio::test]
#[traced_test]
async fn users_remove_contact_returns_400_not_on_account() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = remove_contact(
        &fixture,
        &cookie,
        VerificationMethod::Email("someone-else@domain.com".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[traced_test]
async fn users_remove_contact_returns_400_invalid_email() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = remove_contact(
        &fixture,
        &cookie,
        VerificationMethod::Email("not an email".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[traced_test]
async fn users_remove_contact_returns_401_weak_auth() {
    let (fixture, weak_cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    let res = remove_contact(
        &fixture,
        &weak_cookie,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

/// A removed address is gone: adding it back takes a new code.
#[tokio::test]
#[traced_test]
async fn users_email_returns_200_sends_code_for_removed_email() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = remove_contact(
        &fixture,
        &cookie,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    let sent_before = emails(&fixture).all_msgs().await.len();
    let res = add_email(&fixture, &cookie, "email@domain.com").await;
    assert_eq!(res.status(), StatusCode::OK);
    let res: AddEmailResponse = res.json().await;
    assert_eq!(res.resolution, AddResolution::Added);
    assert_eq!(emails(&fixture).all_msgs().await.len(), sent_before + 1);
}

/// A removed address can't reset the password of the account it left.
#[tokio::test]
#[traced_test]
async fn users_password_reset_code_returns_200_sends_nothing_to_removed_email() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = remove_contact(
        &fixture,
        &cookie,
        VerificationMethod::Email("email@domain.com".to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);

    let sent_before = emails(&fixture).all_msgs().await.len();
    let res = fixture
        .client
        .post("/api/users/password-reset-code")
        .json(&PasswordResetCodeRequest {
            method: VerificationMethod::Email("email@domain.com".to_string()),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(emails(&fixture).all_msgs().await.len(), sent_before);
}

/// The newsletter is a list of its own: subscribing puts nothing on the account.
#[tokio::test]
#[traced_test]
async fn users_subscribe_newsletter_returns_200_adds_no_contact() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = fixture
        .client
        .post("/api/users/subscribe-newsletter")
        .header("Cookie", &cookie)
        .json(&EmailRequest {
            email: "newsletter@domain.com".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let user = get_user(&fixture, &cookie).await;
    assert_eq!(user.user.emails, vec!["email@domain.com".to_string()]);
}

/// An address on the newsletter belongs to no account, so a user can still add it.
#[tokio::test]
#[traced_test]
async fn users_email_returns_200_newsletter_email_can_be_added() {
    let (fixture, cookie) = TestFixture::with_auth(FixtureOptions::new()).await;

    let res = fixture
        .client
        .post("/api/users/subscribe-newsletter")
        .json(&EmailRequest {
            email: "newsletter@domain.com".to_string(),
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    let res = add_email(&fixture, &cookie, "newsletter@domain.com").await;
    assert_eq!(res.status(), StatusCode::OK);
    let res: AddEmailResponse = res.json().await;
    assert_eq!(res.resolution, AddResolution::Added);
}
