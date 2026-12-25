use std::any::Any;

use crate::{
    fixture::{get_auth_cookie, FixtureOptions, TestFixture, TestSmsSender},
    fixture_email::TestEmailSender,
    fixture_sms::{first_otp, second_otp, third_otp},
};
use ant_on_the_web::users::{
    AddEmailRequest, AddEmailResponse, AddPhoneNumberRequest, AddPhoneNumberResponse,
    AddResolution, GetUserResponse, LoginRequest, SignupRequest, VerificationAttemptRequest,
    VerificationSubmission,
};
use http::StatusCode;
use serde_json::json;
use serde_json_assert::assert_json_eq;
use tracing_test::traced_test;

#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_401_if_unauthenticated_call() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    {
        let req = VerificationAttemptRequest {
            method: VerificationSubmission::Phone {
                phone_number: "+1 (111) 222-3333".to_string(),
                otp: "otp".to_string(),
            },
        };

        let res = fixture
            .client
            .post("/api/users/verification-attempt")
            .header("Cookie", "typesofants_auth=other")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_200_with_different_cookie_headers() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    let phone = "+1 (111) 222-3333".to_string();
    {
        let req = AddPhoneNumberRequest {
            phone_number: phone.clone(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/phone-number")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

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
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let new_cookie = get_auth_cookie(res.headers());
        assert!(new_cookie.contains("typesofants_auth="));
        assert!(new_cookie.contains("HttpOnly"));

        // They must be different!
        assert_ne!(new_cookie, cookie);
    }
}

#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_200_with_different_cookie_headers_even_if_already_authn(
) {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    let phone = "+1 (111) 222-4444".to_string();
    {
        let req = AddPhoneNumberRequest {
            phone_number: phone.clone(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/phone-number")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let res: AddPhoneNumberResponse = res.json().await;
        assert_eq!(res.resolution, AddResolution::Added);
    }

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
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let new_cookie = get_auth_cookie(res.headers());
        assert!(new_cookie.contains("typesofants_auth="));
        assert!(new_cookie.contains("HttpOnly"));

        // They must be different!
        assert_ne!(new_cookie, cookie);
    }
}

#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_400_for_unknown_phone_number() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;
    {
        let req = VerificationAttemptRequest {
            method: VerificationSubmission::Phone {
                phone_number: "+1 (111) 222-4444".to_string(),
                otp: "wrong".to_string(),
            },
        };

        let res = fixture
            .client
            .post("/api/users/verification-attempt")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_400_for_wrong_or_too_many_attempts() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    let phone = "+1 (111) 222-3333".to_string();
    {
        let req = AddPhoneNumberRequest {
            phone_number: phone.clone(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/phone-number")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
        let res: AddPhoneNumberResponse = res.json().await;
        assert_eq!(res.resolution, AddResolution::Added);
    }

    for _ in 0..10 {
        let req = VerificationAttemptRequest {
            method: VerificationSubmission::Phone {
                phone_number: phone.clone(),
                otp: "wrong".to_string(),
            },
        };

        let res = fixture
            .client
            .post("/api/users/verification-attempt")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    // Even the correct one fails after too many bad attempts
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
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_200_after_only_signup_no_login() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let cookie = {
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
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({ "__type": "SignupResponse" })
        );

        cookie
    };

    let phone = "+1 (111) 222-3333".to_string();
    {
        let req = AddPhoneNumberRequest {
            phone_number: phone.clone(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/phone-number")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    {
        let req = VerificationAttemptRequest {
            method: VerificationSubmission::Phone {
                phone_number: "+1 (111) 222-3333".to_string(),
                otp: first_otp(),
            },
        };

        let res = fixture
            .client
            .post("/api/users/verification-attempt")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let new_cookie = get_auth_cookie(res.headers());
        assert_ne!(new_cookie, cookie);
    }
}

/// This test fixes https://github.com/kaspar-p/types-of-ants/issues/3123 by
/// ensuring that the /phone-number endpoint that allow users to
/// associate new phone numbers only accepts weak auth if the user has never
/// associated a phone number, effectively they are not done signing up.
/// It should return a 400 if the user doing /phone-number is attempting
/// with a number they don't already have associated.
/// TODO: same for /email when it exists.
#[tokio::test]
#[traced_test]
async fn users_phone_number_returns_401_if_weak_auth_when_user_has_already_2fa_verified_with_different_number(
) {
    // The user has completed signup with 2fa
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let weak_auth_cookie = {
        let req = LoginRequest {
            method: ant_on_the_web::users::LoginMethod::Username("user".to_string()),
            password: "my-ant-password".to_string(),
        };

        let res = fixture
            .client
            .post("/api/users/login")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        get_auth_cookie(res.headers())
    };

    // existing phone number works
    let phone = "+1 (111) 222-3333".to_string();
    {
        let req = AddPhoneNumberRequest {
            phone_number: phone.clone(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/phone-number")
            .header("Cookie", &weak_auth_cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    // new phone number does not work
    let phone = "+1 (999) 888-7777".to_string();
    {
        let req = AddPhoneNumberRequest {
            phone_number: phone.clone(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/phone-number")
            .header("Cookie", &weak_auth_cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}

/// This test fixes https://github.com/kaspar-p/types-of-ants/issues/3123 by
/// ensuring that the /phone-number endpoint that allow users to
/// associate new phone numbers only accepts weak auth if the user has never
/// associated a phone number, effectively they are not done signing up.
/// It should return a 400 if the user doing /phone-number is attempting
/// with a number they don't already have associated.
/// TODO: same for /email when it exists.
#[tokio::test]
#[traced_test]
async fn users_email_returns_401_if_weak_auth_when_user_has_already_2fa_verified_with_different_number(
) {
    // The user has completed signup with 2fa
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let weak_auth_cookie = {
        let req = LoginRequest {
            method: ant_on_the_web::users::LoginMethod::Username("user".to_string()),
            password: "my-ant-password".to_string(),
        };

        let res = fixture
            .client
            .post("/api/users/login")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        get_auth_cookie(res.headers())
    };

    // existing phone number works
    let email = "email@domain.com".to_string();
    {
        let req = AddEmailRequest {
            email: email.clone(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/email")
            .header("Cookie", &weak_auth_cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    // new email does not work
    let email = "email2@domain.com".to_string();
    {
        let req = AddEmailRequest {
            email: email.clone(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/email")
            .header("Cookie", &weak_auth_cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}

/// This test fixes https://github.com/kaspar-p/types-of-ants/issues/3123 by
/// ensuring that the /phone-number endpoint that allow users to
/// associate new phone numbers only accepts weak auth if the user has never
/// associated a phone number, effectively they are not done signing up.
/// TODO: same for /email when it exists.
#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_401_if_weak_auth_when_user_has_already_2fa_verified() {
    // The user has completed signup with 2fa
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let weak_auth_cookie = {
        let req = LoginRequest {
            method: ant_on_the_web::users::LoginMethod::Username("user".to_string()),
            password: "my-ant-password".to_string(),
        };

        let res = fixture
            .client
            .post("/api/users/login")
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        get_auth_cookie(res.headers())
    };

    // unknown number returns 400
    {
        let req = VerificationAttemptRequest {
            method: VerificationSubmission::Phone {
                phone_number: "+1 (999) 888-7777".to_string(),
                otp: "some-msg".to_string(),
            },
        };

        let res = fixture
            .client
            .post("/api/users/verification-attempt")
            .header("Cookie", &weak_auth_cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    // existing (correct) number returns 200
    {
        let phone = "+1 (111) 222-3333".to_string();
        {
            let req = AddPhoneNumberRequest {
                phone_number: phone.clone(),
                force_send: true,
            };

            let res = fixture
                .client
                .post("/api/users/phone-number")
                .header("Cookie", &weak_auth_cookie)
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
        }

        {
            let req = VerificationAttemptRequest {
                method: VerificationSubmission::Phone {
                    phone_number: phone.clone(),
                    otp: third_otp(),
                },
            };

            let res = fixture
                .client
                .post("/api/users/verification-attempt")
                .header("Cookie", &weak_auth_cookie)
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
        }
    }
}

#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_200_and_adds_phone_number_to_user() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    {
        let req = AddPhoneNumberRequest {
            phone_number: "+1 (111) 222-3333".to_string(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/phone-number")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let res: AddPhoneNumberResponse = res.json().await;
        assert_eq!(res.resolution, AddResolution::Added);
    }

    let cookie = {
        let req = VerificationAttemptRequest {
            method: VerificationSubmission::Phone {
                phone_number: "+1 (111) 222-3333".to_string(),
                otp: first_otp(),
            },
        };

        let res = fixture
            .client
            .post("/api/users/verification-attempt")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let new_cookie = get_auth_cookie(res.headers());
        assert_ne!(new_cookie, cookie);

        new_cookie
    };

    {
        let res = fixture
            .client
            .get("/api/users/user")
            .header("Cookie", &cookie)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let res: GetUserResponse = res.json().await;
        assert!(res.user.phone_numbers.contains(&"+11112223333".to_string()));
    }
}

#[tokio::test]
#[traced_test]
async fn users_phone_number_returns_200_after_only_signup_no_login() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let cookie = {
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
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({ "__type": "SignupResponse" })
        );

        cookie
    };

    {
        let req = AddPhoneNumberRequest {
            phone_number: "+1 (111) 222-3333".to_string(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/phone-number")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let res: AddPhoneNumberResponse = res.json().await;
        assert_eq!(res.resolution, AddResolution::Added);

        let sms = fixture.state.sms.as_ref() as &dyn Any;
        let sms = sms.downcast_ref::<TestSmsSender>().unwrap();

        let msgs = sms.all_msgs().await;
        assert_eq!(msgs.len(), 1);

        let msg = msgs.get(0).unwrap();
        assert_eq!(msg.to_phone, "+11112223333");
        assert_eq!(
            msg.content,
            format!("[typesofants.org] your one-time code is: {}", first_otp())
        );
    }

    {
        let req = VerificationAttemptRequest {
            method: VerificationSubmission::Phone {
                phone_number: "+1 (111) 222-3333".to_string(),
                otp: first_otp(),
            },
        };

        let res = fixture
            .client
            .post("/api/users/verification-attempt")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let new_cookie = get_auth_cookie(res.headers());
        assert_ne!(new_cookie, cookie);
    }
}

#[tokio::test]
#[traced_test]
async fn users_phone_number_returns_200_and_sends_new_code() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    {
        let req = AddPhoneNumberRequest {
            phone_number: "+1 (111) 222-3333".to_string(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/phone-number")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let res: AddPhoneNumberResponse = res.json().await;
        assert_eq!(res.resolution, AddResolution::Added);

        let sms = fixture.state.sms.as_ref() as &dyn Any;
        let sms = sms.downcast_ref::<TestSmsSender>().unwrap();

        let msgs = sms.all_msgs().await;
        assert_eq!(msgs.len(), 1);

        let msg = msgs.get(0).unwrap();
        assert_eq!(msg.to_phone, "+11112223333");
        assert_eq!(
            msg.content,
            format!("[typesofants.org] your one-time code is: {}", first_otp())
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_phone_number_returns_200_and_cancels_previous_codes() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    // old one, sends first code
    let f = || async {
        let req = AddPhoneNumberRequest {
            phone_number: "+1 (111) 222-3333".to_string(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/phone-number")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let res: AddPhoneNumberResponse = res.json().await;
        assert_eq!(res.resolution, AddResolution::Added);
    };

    f().await; // send first code
    f().await; // send second, cancel first

    // The previous correct one now fails
    {
        let req = VerificationAttemptRequest {
            method: VerificationSubmission::Phone {
                phone_number: "+1 (111) 222-3333".to_string(),
                otp: first_otp(),
            },
        };

        let res = fixture
            .client
            .post("/api/users/verification-attempt")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    // The actual correct one succeeds
    {
        let req = VerificationAttemptRequest {
            method: VerificationSubmission::Phone {
                phone_number: "+1 (111) 222-3333".to_string(),
                otp: second_otp(),
            },
        };

        let res = fixture
            .client
            .post("/api/users/verification-attempt")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let new_cookie = get_auth_cookie(res.headers());
        assert_ne!(new_cookie, cookie);
    }
}

/// Each resend cancels the code before it, which a resend before it already cancelled.
#[tokio::test]
#[traced_test]
async fn users_phone_number_returns_200_third_code() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    for _ in 0..3 {
        let res = fixture
            .client
            .post("/api/users/phone-number")
            .header("Cookie", &cookie)
            .json(&AddPhoneNumberRequest {
                phone_number: "+1 (111) 222-3333".to_string(),
                force_send: true,
            })
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    let res = fixture
        .client
        .post("/api/users/verification-attempt")
        .header("Cookie", &cookie)
        .json(&VerificationAttemptRequest {
            method: VerificationSubmission::Phone {
                phone_number: "+1 (111) 222-3333".to_string(),
                otp: third_otp(),
            },
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
#[traced_test]
async fn users_email_returns_200_after_only_signup_no_login() {
    let fixture = TestFixture::new(FixtureOptions::new()).await;

    let cookie = {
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
        assert_json_eq!(
            serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
            json!({ "__type": "SignupResponse" })
        );

        cookie
    };

    {
        let req = AddEmailRequest {
            email: "email@domain.com".to_string(),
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

        let res: AddPhoneNumberResponse = res.json().await;
        assert_eq!(res.resolution, AddResolution::Added);

        let email = fixture.state.email.as_ref() as &dyn Any;
        let email = email.downcast_ref::<TestEmailSender>().unwrap();

        let msgs = email.all_msgs().await;
        assert_eq!(msgs.len(), 1);

        let msg = msgs.get(0).unwrap();
        assert_eq!(msg.recipient, "email@domain.com");
        assert_eq!(msg.subject, "your one-time code");
        assert!(msg.content.contains(&first_otp()));
    }

    {
        let req = VerificationAttemptRequest {
            method: VerificationSubmission::Email {
                email: "email@domain.com".to_string(),
                otp: first_otp(),
            },
        };

        let res = fixture
            .client
            .post("/api/users/verification-attempt")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let new_cookie = get_auth_cookie(res.headers());
        assert_ne!(new_cookie, cookie);
    }
}

#[tokio::test]
#[traced_test]
async fn users_email_returns_200_and_sends_new_code() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    {
        let req = AddEmailRequest {
            email: "email@domain.com".to_string(),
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

        let res: AddPhoneNumberResponse = res.json().await;
        assert_eq!(res.resolution, AddResolution::Added);

        let email = fixture.state.email.as_ref() as &dyn Any;
        let email = email.downcast_ref::<TestEmailSender>().unwrap();

        let msgs = email.all_msgs().await;
        assert_eq!(msgs.len(), 1);

        let msg = msgs.get(0).unwrap();
        assert_eq!(msg.recipient, "email@domain.com");
        assert_eq!(msg.subject, "your one-time code");
        assert_eq!(
            msg.content,
            format!(
                "hello,

a login or sign-in request generated a one-time code: {}

if you did not generate this code, someone may be trying to access your account, please reset your \
                 password as soon as possible.

with love,
    the typesofants.org team",
                first_otp()
            )
        );
    }
}

#[tokio::test]
#[traced_test]
async fn users_email_returns_200_and_cancels_previous_codes() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    // old one, sends first code
    let f = || async {
        let req = AddEmailRequest {
            email: "email@domain.com".to_string(),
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

        let res: AddEmailResponse = res.json().await;
        assert_eq!(res.resolution, AddResolution::Added);
    };

    f().await; // send first code
    f().await; // send second, cancel first

    // The previous correct one now fails
    {
        let req = VerificationAttemptRequest {
            method: VerificationSubmission::Email {
                email: "email@domain.com".to_string(),
                otp: first_otp(),
            },
        };

        let res = fixture
            .client
            .post("/api/users/verification-attempt")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    // The actual correct one succeeds
    {
        let req = VerificationAttemptRequest {
            method: VerificationSubmission::Email {
                email: "email@domain.com".to_string(),
                otp: second_otp(),
            },
        };

        let res = fixture
            .client
            .post("/api/users/verification-attempt")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let new_cookie = get_auth_cookie(res.headers());
        assert_ne!(new_cookie, cookie);
    }
}

/// Logs "user" in with their password, returning the weak cookie that only reaches two-factor.
/// Each resend cancels the code before it, which a resend before it already cancelled.
#[tokio::test]
#[traced_test]
async fn users_email_returns_200_third_code() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    for _ in 0..3 {
        let res = fixture
            .client
            .post("/api/users/email")
            .header("Cookie", &cookie)
            .json(&AddEmailRequest {
                email: "email@domain.com".to_string(),
                force_send: true,
            })
            .send()
            .await;
        assert_eq!(res.status(), StatusCode::OK);
    }

    let res = fixture
        .client
        .post("/api/users/verification-attempt")
        .header("Cookie", &cookie)
        .json(&VerificationAttemptRequest {
            method: VerificationSubmission::Email {
                email: "email@domain.com".to_string(),
                otp: third_otp(),
            },
        })
        .send()
        .await;
    assert_eq!(res.status(), StatusCode::OK);
}

async fn log_in(fixture: &TestFixture) -> String {
    let req = LoginRequest {
        method: ant_on_the_web::users::LoginMethod::Username("user".to_string()),
        password: "my-ant-password".to_string(),
    };

    let res = fixture
        .client
        .post("/api/users/login")
        .json(&req)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);

    get_auth_cookie(res.headers())
}

/// Finishes two-factor by email for a weak cookie, returning the full cookie.
async fn two_factor_by_email(fixture: &TestFixture, weak_cookie: &str, email: &str) -> String {
    {
        let req = AddEmailRequest {
            email: email.to_string(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/email")
            .header("Cookie", weak_cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    let sender = fixture.state.email.as_ref() as &dyn Any;
    let sender = sender.downcast_ref::<TestEmailSender>().unwrap();

    let req = VerificationAttemptRequest {
        method: VerificationSubmission::Email {
            email: email.to_string(),
            otp: sender.last_otp().await,
        },
    };

    let res = fixture
        .client
        .post("/api/users/verification-attempt")
        .header("Cookie", weak_cookie)
        .json(&req)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);

    get_auth_cookie(res.headers())
}

/// Every login's two-factor leaves one more verified code for the email, and the email stays
/// verified however many there are.
#[tokio::test]
#[traced_test]
async fn users_email_returns_200_sends_code_to_email_verified_twice() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let weak_cookie = log_in(&fixture).await;
    two_factor_by_email(&fixture, &weak_cookie, "email@domain.com").await;

    let weak_cookie = log_in(&fixture).await;
    {
        let req = AddEmailRequest {
            email: "email@domain.com".to_string(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/email")
            .header("Cookie", &weak_cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);

        let sender = fixture.state.email.as_ref() as &dyn Any;
        let sender = sender.downcast_ref::<TestEmailSender>().unwrap();
        let msgs = sender.all_msgs().await;
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs.last().unwrap().recipient, "email@domain.com");
    }
}

#[tokio::test]
#[traced_test]
async fn users_verification_attempt_returns_200_email_verified_twice() {
    let (fixture, _) = TestFixture::with_auth(FixtureOptions::new()).await;

    let weak_cookie = log_in(&fixture).await;
    two_factor_by_email(&fixture, &weak_cookie, "email@domain.com").await;

    let weak_cookie = log_in(&fixture).await;
    let cookie = two_factor_by_email(&fixture, &weak_cookie, "email@domain.com").await;

    let res = fixture
        .client
        .get("/api/users/user")
        .header("Cookie", &cookie)
        .send()
        .await;

    assert_eq!(res.status(), StatusCode::OK);
}

/// Anyone who can read the logs could otherwise log in as the user.
#[tokio::test]
#[traced_test]
async fn users_email_returns_200_logs_no_code() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    {
        let req = AddEmailRequest {
            email: "email@domain.com".to_string(),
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

    let sender = fixture.state.email.as_ref() as &dyn Any;
    let sender = sender.downcast_ref::<TestEmailSender>().unwrap();
    assert!(!logs_contain(&sender.last_otp().await));
}

/// Anyone who can read the logs could otherwise log in as the user.
#[tokio::test]
#[traced_test]
async fn users_phone_number_returns_200_logs_no_code() {
    let (fixture, cookie) = TestFixture::with_weak_auth(FixtureOptions::new()).await;

    {
        let req = AddPhoneNumberRequest {
            phone_number: "+1 (111) 222-3333".to_string(),
            force_send: true,
        };

        let res = fixture
            .client
            .post("/api/users/phone-number")
            .header("Cookie", &cookie)
            .json(&req)
            .send()
            .await;

        assert_eq!(res.status(), StatusCode::OK);
    }

    let sender = fixture.state.sms.as_ref() as &dyn Any;
    let sender = sender.downcast_ref::<TestSmsSender>().unwrap();
    assert!(!logs_contain(&sender.last_otp().await));
}
