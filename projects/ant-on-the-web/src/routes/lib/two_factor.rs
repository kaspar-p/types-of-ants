use crate::{
    email::{EmailError, EmailSender},
    err::{ValidationError, ValidationMessage},
    sms::{SmsError, SmsSender},
};

use super::err::AntOnTheWebError;
pub use ant_data_farm::users::VerificationMethod;
use ant_data_farm::{
    users::{User, UserId},
    verifications::VerificationResult,
    AntDataFarmClient,
};
use ant_library::rng::{RandAdapter, Rng};
use chrono::Duration;
use rand::distr::SampleString;
use serde::{Deserialize, Serialize};
use tracing::info;

#[derive(Debug, Serialize, Deserialize)]
pub struct VerificationStatus {
    pub not_verified: Vec<VerificationMethod>,
    pub verified: Vec<VerificationMethod>,
}

/// Where a code went, as much of it as someone who knows only the password may see: the first
/// letter and the domain of an email, the last four digits of a phone number.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "method", rename_all = "camelCase")]
pub enum MaskedContact {
    Email {
        masked: String,
    },
    Phone {
        #[serde(rename = "lastDigits")]
        last_digits: String,
    },
}

impl MaskedContact {
    pub fn new(contact: &VerificationMethod) -> Self {
        match contact {
            VerificationMethod::Email(email) => {
                let (local, domain) = email.rsplit_once('@').unwrap_or((email, ""));
                let first: String = local.chars().take(1).collect();
                MaskedContact::Email {
                    masked: format!("{first}\u{2022}\u{2022}\u{2022}@{domain}"),
                }
            }
            VerificationMethod::Phone(phone_number) => {
                let digits: Vec<char> = phone_number.chars().filter(char::is_ascii_digit).collect();
                MaskedContact::Phone {
                    last_digits: digits[digits.len().saturating_sub(4)..].iter().collect(),
                }
            }
        }
    }
}

pub async fn user_is_two_factor_verified(
    dao: &AntDataFarmClient,
    user: &User,
) -> Result<VerificationStatus, anyhow::Error> {
    let mut verified: Vec<VerificationMethod> = vec![];
    let mut not_verified: Vec<VerificationMethod> = vec![];

    for phone_number in &user.phone_numbers {
        if !dao
            .verifications
            .is_phone_number_verified(&user.user_id, &phone_number)
            .await?
        {
            not_verified.push(VerificationMethod::Phone(phone_number.clone()));
        } else {
            verified.push(VerificationMethod::Phone(phone_number.clone()));
        }
    }

    for email in &user.emails {
        if !dao
            .verifications
            .is_email_verified(&user.user_id, &email)
            .await?
        {
            not_verified.push(VerificationMethod::Email(email.clone()));
        } else {
            verified.push(VerificationMethod::Email(email.clone()));
        }
    }

    return Ok(VerificationStatus {
        verified,
        not_verified,
    });
}

pub enum VerificationReceipt {
    Success { user_id: UserId },
    Failed,
}

/// What a one-time code is for, which its message tells the user.
#[derive(Clone, Copy)]
pub enum CodePurpose {
    /// Signing up or logging in.
    TwoFactor,
    /// A logged-in user adding a contact to their account, from their profile.
    AddContact,
    PasswordReset,
}

impl CodePurpose {
    fn email(&self, otp: &str) -> (String, String) {
        match self {
            CodePurpose::TwoFactor => (
                "your one-time code".to_string(),
                format!(
                    "hello,

a login or sign-in request generated a one-time code: {otp}

if you did not generate this code, someone may be trying to access your account, please reset \
                     your password as soon as possible.

with love,
    the typesofants.org team"
                ),
            ),
            CodePurpose::AddContact => (
                "add this email to typesofants.org".to_string(),
                format!(
                    "hello,

someone asked to add this email address to their typesofants.org account. the one-time code \
                     is: {otp}

if this wasn't you, you can ignore this email, the address will not be added.

with love,
    the typesofants.org team"
                ),
            ),
            CodePurpose::PasswordReset => (
                "your password reset code".to_string(),
                format!(
                    "hello,

someone asked to reset your typesofants.org password. your one-time code is: {otp}

if you did not ask for this, you can ignore this email, your password has not changed.

with love,
    the typesofants.org team"
                ),
            ),
        }
    }

    fn text(&self, otp: &str) -> String {
        match self {
            CodePurpose::TwoFactor => format!("[typesofants.org] your one-time code is: {otp}"),
            CodePurpose::AddContact => {
                format!("[typesofants.org] your code to add this phone number to your account is: {otp}")
            }
            CodePurpose::PasswordReset => {
                format!("[typesofants.org] your password reset code is: {otp}")
            }
        }
    }
}

/// Send a verification code to a user's email address.
/// Assumes there are no previous verification requests out, it is invalid to have more than 1 at a time.
async fn send_email_verification_code(
    dao: &AntDataFarmClient,
    email_sender: &dyn EmailSender,
    rng: &dyn Rng,
    user_id: &UserId,
    email: &str,
    purpose: CodePurpose,
) -> Result<(), AntOnTheWebError> {
    let otp = "ant-".to_string()
        + &rand::distr::Alphanumeric
            .sample_string(&mut RandAdapter(rng), 5)
            .to_lowercase();
    let otp_hash = ant_library::crypto::make_password_hash(&otp).await?;

    info!("Starting email verification for {user_id} on {email}");
    let verification = dao
        .verifications
        .start_email_verification(&user_id, &email, Duration::minutes(5), &otp_hash)
        .await?;

    info!("Sending one-time password. Omitting logging it.");

    let (subject, content) = purpose.email(&otp);

    let send_id = email_sender
        .send_email(email, subject, content)
        .await
        .map_err(|e| match e {
            EmailError::InternalServerError(e) => AntOnTheWebError::InternalServerError {
                id: "ANT-ERR-120",
                err: Some(e),
            },
        })?;

    dao.verifications
        .update_verification_with_send_id(&verification, &send_id)
        .await?;

    info!("Email verification started, waiting user's response.");

    Ok(())
}

pub async fn resend_email_verification_code(
    dao: &AntDataFarmClient,
    email_sender: &dyn EmailSender,
    rng: &dyn Rng,
    user_id: &UserId,
    email: &str,
    purpose: CodePurpose,
) -> Result<(), AntOnTheWebError> {
    dao.verifications
        .cancel_outstanding_email_verifications(email)
        .await?;

    return send_email_verification_code(dao, email_sender, rng, user_id, email, purpose).await;
}

async fn receive_email_verification_code(
    dao: &AntDataFarmClient,
    attemptor_user_id: Option<&UserId>,
    email: &str,
    otp_attempt: &str,
) -> Result<VerificationReceipt, anyhow::Error> {
    info!("Attempting to verify 2fa attempt");
    let verified = dao
        .verifications
        .attempt_email_verification(attemptor_user_id, &email, &otp_attempt)
        .await?;

    match verified {
        VerificationResult::Success {
            user_id: verified_user_id,
        } => {
            if let Some(user_id) = attemptor_user_id {
                assert_eq!(
                    *user_id, verified_user_id,
                    "2fa attempt should have the same requesting-user as receiving-user!"
                );
            }

            Ok(VerificationReceipt::Success {
                user_id: verified_user_id,
            })
        }
        VerificationResult::NoVerificationFound => {
            info!("No such verification found");
            return Ok(VerificationReceipt::Failed);
        }
        VerificationResult::Failed { attempts } => {
            if attempts >= 5 {
                info!("Too many attempts, cancelling verifications");
                dao.verifications
                    .cancel_outstanding_email_verifications(&email)
                    .await?;
            }
            info!("two-factor attempt failed");
            return Ok(VerificationReceipt::Failed);
        }
    }
}

/// Based on the received email verification request.
/// Ensures that if the user has attempted too many times, the attempt is marked as cancelled
/// so that the user can "resend".
///
/// Returns true if the user is verified, false if not. The user may have more attempts or not,
/// if the return value is false.
///
/// This is a dangerous function, use only when user is authenticated or similar requirements.
///
/// Should be used when there is a user token, e.g. initial signup (weak token) or adding new email
/// to an existing account (strong token).
pub async fn receive_email_verification_code_for_user(
    dao: &AntDataFarmClient,
    attemptor_user_id: &UserId,
    email: &str,
    otp_attempt: &str,
) -> Result<VerificationReceipt, anyhow::Error> {
    receive_email_verification_code(dao, Some(attemptor_user_id), email, otp_attempt).await
}

/// Based on the received email verification request.
/// Ensures that if the user has attempted too many times, the attempt is marked as cancelled
/// so that the user can "resend".
///
/// Returns true if the user is verified, false if not. The user may have more attempts or not,
/// if the return value is false.
///
/// This is a dangerous function, use only when user is authenticated or similar requirements.
///
/// Should ONLY be used for password reset, otherwise see [`receive_email_verification_code_for_user`].
pub async fn receive_email_verification_code_for_anyone(
    dao: &AntDataFarmClient,
    email: &str,
    otp_attempt: &str,
) -> Result<VerificationReceipt, anyhow::Error> {
    receive_email_verification_code(dao, None, email, otp_attempt).await
}

/// Send a verification message to the user's phone number.
/// Assumes that there are no previous verification requests out, it is invalid to have more than 1 at a time.
async fn send_phone_verification_code(
    dao: &AntDataFarmClient,
    sms: &dyn SmsSender,
    rng: &dyn Rng,
    user_id: &UserId,
    phone_number: &str,
    purpose: CodePurpose,
) -> Result<(), AntOnTheWebError> {
    let otp = "ant-".to_string()
        + &rand::distr::Alphanumeric
            .sample_string(&mut RandAdapter(rng), 5)
            .to_lowercase();
    let otp_hash = ant_library::crypto::make_password_hash(&otp).await?;

    info!("Starting phone number verification for {user_id} on {phone_number}");
    let verification = dao
        .verifications
        .start_phone_number_verification(&user_id, &phone_number, Duration::minutes(5), &otp_hash)
        .await?;

    info!("Sending one-time password. Omitting logging it.");
    let content = purpose.text(&otp);

    let send_id = sms
        .send_msg(&phone_number, &content)
        .await
        .map_err(|e| match e {
            SmsError::BadPhoneNumber => AntOnTheWebError::ValidationError(ValidationError::one(
                ValidationMessage::new("phone", "Phone number cannot receive messages"),
            )),
            SmsError::InternalServerError(e) => AntOnTheWebError::InternalServerError {
                id: "ANT-ERR-121",
                err: Some(e),
            },
        })?;

    dao.verifications
        .update_verification_with_send_id(&verification, &send_id)
        .await?;

    info!("Phone verification started, waiting user's response.");

    Ok(())
}

pub async fn resend_phone_verification_code(
    dao: &AntDataFarmClient,
    sms: &dyn SmsSender,
    rng: &dyn Rng,
    user_id: &UserId,
    phone_number: &str,
    purpose: CodePurpose,
) -> Result<(), AntOnTheWebError> {
    dao.verifications
        .cancel_outstanding_phone_number_verifications(phone_number)
        .await?;

    return send_phone_verification_code(dao, sms, rng, user_id, phone_number, purpose).await;
}

/// Sends a new code to the contact, by email or text, cancelling any it was sent before.
pub async fn resend_verification_code(
    dao: &AntDataFarmClient,
    email_sender: &dyn EmailSender,
    sms: &dyn SmsSender,
    rng: &dyn Rng,
    user_id: &UserId,
    contact: &VerificationMethod,
    purpose: CodePurpose,
) -> Result<(), AntOnTheWebError> {
    match contact {
        VerificationMethod::Email(email) => {
            resend_email_verification_code(dao, email_sender, rng, user_id, email, purpose).await
        }
        VerificationMethod::Phone(phone_number) => {
            resend_phone_verification_code(dao, sms, rng, user_id, phone_number, purpose).await
        }
    }
}

/// Based on the received phone verification request.
/// Ensures that if the user has attempted too many times, the attempt is marked as cancelled
/// so that the user can "resend".
///
/// Returns true if the user is verified, false if not. The user may have more attempts or not,
/// if the return value is false.
///
/// This is a dangerous function, use only when user is authenticated or similar requirements.
async fn receive_phone_verification_code(
    dao: &AntDataFarmClient,
    attemptor_user_id: Option<&UserId>,
    phone_number: &str,
    otp_attempt: &str,
) -> Result<VerificationReceipt, anyhow::Error> {
    info!("Attempting to verify 2fa attempt");
    let verified = dao
        .verifications
        .attempt_phone_number_verification(attemptor_user_id, &phone_number, &otp_attempt)
        .await?;

    match verified {
        VerificationResult::Success {
            user_id: verified_user_id,
        } => {
            if let Some(user_id) = attemptor_user_id {
                assert_eq!(
                    *user_id, verified_user_id,
                    "2fa attempt should have the same requesting-user as receiving-user!"
                );
            }

            Ok(VerificationReceipt::Success {
                user_id: verified_user_id,
            })
        }
        VerificationResult::NoVerificationFound => {
            info!("No such verification found");
            return Ok(VerificationReceipt::Failed);
        }
        VerificationResult::Failed { attempts } => {
            if attempts >= 5 {
                info!("Too many attempts, cancelling verifications");
                dao.verifications
                    .cancel_outstanding_phone_number_verifications(&phone_number)
                    .await?;
            }
            info!("two-factor attempt failed");
            return Ok(VerificationReceipt::Failed);
        }
    }
}

/// Based on the received phone verification request.
/// Ensures that if the user has attempted too many times, the attempt is marked as cancelled
/// so that the user can "resend".
///
/// Returns true if the user is verified, false if not. The user may have more attempts or not,
/// if the return value is false.
///
/// This is a dangerous function, use only when user is authenticated or similar requirements.
pub async fn receive_phone_verification_code_for_user(
    dao: &AntDataFarmClient,
    user_id: &UserId,
    phone_number: &str,
    otp_attempt: &str,
) -> Result<VerificationReceipt, anyhow::Error> {
    receive_phone_verification_code(dao, Some(user_id), phone_number, otp_attempt).await
}

/// Based on the received phone verification request.
/// Ensures that if the user has attempted too many times, the attempt is marked as cancelled
/// so that the user can "resend".
///
/// Returns true if the user is verified, false if not. The user may have more attempts or not,
/// if the return value is false.
///
/// This is a dangerous function, use only when user is authenticated or similar requirements.
pub async fn receive_phone_verification_code_for_anyone(
    dao: &AntDataFarmClient,
    phone_number: &str,
    otp_attempt: &str,
) -> Result<VerificationReceipt, anyhow::Error> {
    receive_phone_verification_code(dao, None, phone_number, otp_attempt).await
}

/// Checks a code sent to the contact for the user, by email or text, see
/// [`receive_email_verification_code_for_user`].
pub async fn receive_verification_code_for_user(
    dao: &AntDataFarmClient,
    user_id: &UserId,
    contact: &VerificationMethod,
    otp_attempt: &str,
) -> Result<VerificationReceipt, anyhow::Error> {
    match contact {
        VerificationMethod::Email(email) => {
            receive_email_verification_code_for_user(dao, user_id, email, otp_attempt).await
        }
        VerificationMethod::Phone(phone_number) => {
            receive_phone_verification_code_for_user(dao, user_id, phone_number, otp_attempt).await
        }
    }
}

/// Checks a code sent to the contact for whoever it was sent for, by email or text. Should ONLY
/// be used for password reset, see [`receive_email_verification_code_for_anyone`].
pub async fn receive_verification_code_for_anyone(
    dao: &AntDataFarmClient,
    contact: &VerificationMethod,
    otp_attempt: &str,
) -> Result<VerificationReceipt, anyhow::Error> {
    match contact {
        VerificationMethod::Email(email) => {
            receive_email_verification_code_for_anyone(dao, email, otp_attempt).await
        }
        VerificationMethod::Phone(phone_number) => {
            receive_phone_verification_code_for_anyone(dao, phone_number, otp_attempt).await
        }
    }
}
