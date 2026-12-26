use std::str::FromStr;

use crate::{
    err::ValidationError,
    routes::lib::{
        auth::{make_auth_cookie, make_weak_auth_cookie, AUTH_COOKIE_NAME},
        err::ValidationMessage,
        response::AntOnTheWebResponse,
        two_factor,
    },
    state::{ApiRoutes, ApiState, InnerApiState},
    two_factor::{CodePurpose, MaskedContact, VerificationMethod, VerificationReceipt},
};
use ant_data_farm::{
    users::{User, UserId},
    AntDataFarmClient, DaoTrait,
};
use ant_library::routes::Routes;
use axum::{
    extract::{Path, State},
    routing::{get, post},
    Json,
};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use tower_cookies::Cookies;
use tracing::{debug, info};

use super::lib::{
    auth::{
        authenticate, authenticate_or_weak_matching_method, authenticate_weak, cookie_defaults,
        AuthClaims,
    },
    err::AntOnTheWebError,
    jwt::{decode_jwt_for_audience, encode_jwt},
};

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailRequest {
    pub email: String,
}
/// Subscribes an address to the newsletter, which belongs to no account: logged in or not, the
/// account's emails don't change.
async fn subscribe_email(
    State(InnerApiState { dao, .. }): ApiState,
    Json(EmailRequest {
        email: unsafe_email,
    }): Json<EmailRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let canonical_email = match canonicalize_email(&unsafe_email) {
        Ok(e) => e,
        Err(e) => {
            info!("email invalid {e}");
            return Err(AntOnTheWebError::ValidationError(ValidationError::one(
                ValidationMessage::invalid("email"),
            )));
        }
    };

    if !dao.newsletter.subscribe(&canonical_email).await? {
        return Err(AntOnTheWebError::ConflictError {
            msg: "Already subscribed!",
        });
    }

    return Ok(AntOnTheWebResponse::SubscribeNewsletterResponse);
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GetUserResponse {
    pub user: User,
    pub pending_emails: Vec<String>,
    pub pending_phone_numbers: Vec<String>,
}
async fn get_user_by_name(
    auth: AuthClaims,
    path: Option<Path<String>>,
    State(InnerApiState { dao, .. }): ApiState,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    // AuthN
    let user = authenticate(&auth, &dao).await?;

    if path.is_none() {
        return user_response(&dao, user).await;
    }

    let user_name = path.unwrap().0;

    // AuthZ
    if user.username != user_name {
        return Err(AntOnTheWebError::AccessDenied(Some(
            user.user_id.to_string(),
        )));
    }
    info!("Granted access to {}", user.user_id);

    let user = dao.users.get_one_by_user_name(&user_name).await?.unwrap();
    return user_response(&dao, user).await;
}

/// The user, and the contacts they sent a code to that aren't on their account yet.
async fn user_response(
    dao: &AntDataFarmClient,
    user: User,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let pending = dao.verifications.pending_contacts(&user.user_id).await?;

    Ok(AntOnTheWebResponse::GetUserResponse(GetUserResponse {
        user,
        pending_emails: pending.emails,
        pending_phone_numbers: pending.phone_numbers,
    }))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ChangeUsernameRequest {
    pub username: String,
}
async fn change_username(
    auth: AuthClaims,
    State(InnerApiState { dao, released, .. }): ApiState,
    Json(req): Json<ChangeUsernameRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let user = authenticate(&auth, &dao).await?;

    let validations = validate_username(&req.username);
    if validations.len() > 0 {
        return Err(AntOnTheWebError::ValidationError(ValidationError::many(
            validations,
        )));
    }

    let other = dao.users.get_one_by_user_name(&req.username).await?;

    match other {
        Some(other) => {
            if other.user_id == user.user_id {
                return Err(AntOnTheWebError::ValidationError(ValidationError::one(
                    ValidationMessage::new("username", "Must not be your current username."),
                )));
            } else {
                return Err(AntOnTheWebError::ConflictError {
                    msg: "Username already in use.",
                });
            }
        }
        None => {
            dao.users
                .change_username(&user.user_id, &req.username)
                .await?;
            // Released ants say who suggested them by name.
            released.forget();

            Ok(AntOnTheWebResponse::ChangeUsernameResponse)
        }
    }
}

async fn logout(
    auth: AuthClaims,
    cookies: Cookies,
    State(InnerApiState { dao, .. }): ApiState,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    authenticate(&auth, &dao).await?;

    let mut cookie_expiration = cookie_defaults(AUTH_COOKIE_NAME, "".to_string()).build();
    cookie_expiration.make_removal();

    cookies.add(cookie_expiration);

    return Ok(AntOnTheWebResponse::LogoutResponse);
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub enum LoginMethod {
    #[serde(rename = "username")]
    Username(String),
    #[serde(rename = "email")]
    Email(String),
    #[serde(rename = "phoneNumber")]
    Phone(String),
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct LoginRequest {
    pub method: LoginMethod,
    pub password: String,
}

/// A number without a country code is a US or Canadian one, both +1. One with a country code is
/// parsed without a default: given US, the parser strips a leading 1 from an area code no real
/// number has, so "+1 (111) 222-3333" would become "+112223333".
fn canonicalize_phone_number(phone_number: &str) -> Result<String, anyhow::Error> {
    let default_country = if phone_number.trim_start().starts_with('+') {
        None
    } else {
        Some(phonenumber::country::Id::US)
    };
    Ok(phonenumber::parse(default_country, phone_number)?
        .format()
        .to_string())
}

fn canonicalize_email(email: &str) -> Result<String, anyhow::Error> {
    Ok(email_address::EmailAddress::from_str(email)?
        .as_str()
        .to_string())
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginResponse {
    pub user_id: UserId,
    pub access_token: String,
}
async fn login(
    cookies: Cookies,
    State(InnerApiState { dao, .. }): ApiState,
    Json(login_request): Json<LoginRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    // AuthN: This is the starting entry point for AuthN, so we don't need any auth claims here

    let user: Result<Option<User>, ValidationMessage> = match login_request.method {
        LoginMethod::Email(email) => match canonicalize_email(email.as_str()) {
            Err(e) => {
                info!("Field method.email invalid: {}", e);
                Err(ValidationMessage::invalid("method.email"))
            }
            Ok(email) => Ok(dao.users.get_one_by_email(&email).await?),
        },
        LoginMethod::Phone(phone) => match canonicalize_phone_number(&phone) {
            Err(e) => {
                info!("Field method.phone invalid: {}", e);
                Err(ValidationMessage::invalid("method.phone"))
            }
            Ok(phone) => Ok(dao.users.get_one_by_phone_number(&phone).await?),
        },
        LoginMethod::Username(username) => Ok(dao.users.get_one_by_user_name(&username).await?),
    };

    let user = match user {
        Err(v) => {
            return Err(AntOnTheWebError::ValidationError(ValidationError::one(v)));
        }
        Ok(None) => {
            info!("No user found");
            return Err(AntOnTheWebError::AccessDenied(None));
        }
        Ok(Some(user)) => user,
    };

    if !ant_library::crypto::verify_password_hash(
        login_request.password.as_str(),
        &user.password_hash.as_str(),
    )
    .await?
    {
        info!("Password invalid");
        return Err(AntOnTheWebError::AccessDenied(None));
    }

    // AuthN: Make weak auth cookie because the user still has to 2fa verify. Strong tokens are vended
    // only by the 2fa verification endpoints
    debug!("Password verified, generating jwt token...");
    let (jwt, cookie) = make_weak_auth_cookie(user.user_id.clone())?;

    cookies.add(cookie);

    return Ok(AntOnTheWebResponse::LoginResponse(LoginResponse {
        user_id: user.user_id.clone(),
        access_token: jwt,
    }));
}

#[derive(Debug, Serialize, Deserialize)]
pub enum VerificationSubmission {
    #[serde(rename = "email")]
    Email { email: String, otp: String },

    #[serde(rename = "phone")]
    Phone {
        #[serde(rename = "phoneNumber")]
        phone_number: String,
        otp: String,
    },

    /// The code POST /two-factor-code sent to the user's primary contact.
    #[serde(rename = "primary")]
    Primary { otp: String },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct VerificationAttemptRequest {
    pub method: VerificationSubmission,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum VerificationAttemptResponse {
    WrongInput,
    Success,
}

async fn two_factor_verification_attempt(
    auth: AuthClaims,
    cookies: Cookies,
    State(InnerApiState { dao, .. }): ApiState,
    Json(req): Json<VerificationAttemptRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    // AuthN: Allow weak validations here because the user has to exist, but if this is their first
    // phone number/email 2fa then they won't be able to be strongly authenticated.
    let user = authenticate_weak(&auth, &dao).await?;

    let (method, otp) = match req.method {
        VerificationSubmission::Phone { phone_number, otp } => (
            canonicalize_phone_number(&phone_number)
                .map(VerificationMethod::Phone)
                .map_err(|_| {
                    AntOnTheWebError::ValidationError(ValidationError::one(
                        ValidationMessage::invalid("submission.phoneNumber"),
                    ))
                })?,
            otp,
        ),
        VerificationSubmission::Email { email, otp } => (
            canonicalize_email(&email)
                .map(VerificationMethod::Email)
                .map_err(|_| {
                    AntOnTheWebError::ValidationError(ValidationError::one(
                        ValidationMessage::invalid("submission.email"),
                    ))
                })?,
            otp,
        ),
        VerificationSubmission::Primary { otp } => (
            user.primary_contact.clone().ok_or_else(|| {
                AntOnTheWebError::ValidationError(ValidationError::one(ValidationMessage::msg(
                    "No primary contact.",
                )))
            })?,
            otp,
        ),
    };

    let user = authenticate_or_weak_matching_method(&auth, &dao, &method, user).await?;

    let verification =
        two_factor::receive_verification_code_for_user(&dao, &user.user_id, &method, &otp).await?;

    let verification_user_id = match verification {
        VerificationReceipt::Failed => {
            return Err(AntOnTheWebError::ValidationError(ValidationError::one(
                ValidationMessage::msg("Invalid token."),
            )))
        }
        VerificationReceipt::Success { user_id } => user_id,
    };
    assert_eq!(
        user.user_id, verification_user_id,
        "Invariant: the 2fa attempt should have the requesting-user as receiving-user!"
    );

    info!("Verification succeeded, user authenticated");

    // Add that contact method to the user since it's now verified
    let on_account = match &method {
        VerificationMethod::Phone(p) => user.phone_numbers.contains(p),
        VerificationMethod::Email(e) => user.emails.contains(e),
    };
    if on_account {
        info!("{method:?} already added to user {}", &user.username);
    } else {
        info!("Adding {method:?} to user {}", &user.username);
        match &method {
            VerificationMethod::Phone(p) => {
                dao.users.add_phone_number_to_user(&user.user_id, p).await?
            }
            VerificationMethod::Email(e) => dao.users.add_email_to_user(&user.user_id, e).await?,
        }
    }

    // The first verified contact is where the next login's code goes, until the user picks another.
    if user.primary_contact.is_none() {
        info!("{method:?} is user {}'s primary contact", &user.username);
        dao.users
            .set_primary_contact(&user.user_id, &method)
            .await?;
    }

    // Overwrite the old cookie with a new 2fa cookie
    cookies.add(make_auth_cookie(user.user_id.clone())?.1);

    return Ok(AntOnTheWebResponse::VerificationAttemptResponse(
        VerificationAttemptResponse::Success,
    ));
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwoFactorCodeResponse {
    /// Where the code went, or none: the user has no primary contact, and two-factor asks for one.
    pub sent_to: Option<MaskedContact>,
}

/// Sends a two-factor code to the user's primary contact, so logging in asks only for the code.
async fn two_factor_code(
    auth: AuthClaims,
    State(InnerApiState {
        dao,
        sms,
        rng,
        email,
        ..
    }): ApiState,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    // AuthN: the password alone, as the code is what proves the rest.
    let user = authenticate_weak(&auth, &dao).await?;

    let sent_to = match &user.primary_contact {
        None => {
            info!("user {} has no primary contact", user.user_id);
            None
        }
        Some(contact) => {
            two_factor::resend_verification_code(
                &dao,
                email.as_ref(),
                sms.as_ref(),
                rng.as_ref(),
                &user.user_id,
                contact,
                CodePurpose::TwoFactor,
            )
            .await?;
            Some(MaskedContact::new(contact))
        }
    };

    Ok(AntOnTheWebResponse::TwoFactorCodeResponse(
        TwoFactorCodeResponse { sent_to },
    ))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AddPhoneNumberRequest {
    #[serde(rename = "phoneNumber")]
    pub phone_number: String,

    #[serde(rename = "forceSend")]
    pub force_send: bool,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "resolution")]
pub enum AddResolution {
    #[serde(rename = "added")]
    Added,
    #[serde(rename = "alreadyAdded")]
    AlreadyAdded,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AddPhoneNumberResponse {
    pub resolution: AddResolution,
}

async fn add_phone_number(
    auth: AuthClaims,
    State(InnerApiState { dao, sms, rng, .. }): ApiState,
    Json(req): Json<AddPhoneNumberRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    // AuthN: Allow weak authentication here because during signup process they need to be able
    // to add a phone number to get it validated. However, we only allow the user to be weakly
    // authenticated if they don't have any phone numbers or emails associated.
    let user = authenticate_weak(&auth, &dao).await?;

    info!("User adding phone number");
    let canonical_phone_number = {
        let validations = {
            let mut validations: Vec<ValidationMessage> = vec![];

            let canonical_phone_number = match canonicalize_phone_number(req.phone_number.as_str())
            {
                Ok(phone) => Ok(phone),
                Err(e) => {
                    info!("phone number {} was invalid: {}", req.phone_number, e);
                    validations.push(ValidationMessage::invalid("phoneNumber"));
                    Err(())
                }
            };

            match validations.as_slice() {
                &[] => Ok(canonical_phone_number.unwrap()),
                _ => Err(validations),
            }
        };

        validations.map_err(|v| AntOnTheWebError::ValidationError(ValidationError::many(v)))?
    };

    let method = two_factor::VerificationMethod::Phone(canonical_phone_number.clone());
    let user = authenticate_or_weak_matching_method(&auth, &dao, &method, user).await?;

    let already_added = {
        let by_phone_number = dao
            .users
            .get_one_by_phone_number(&canonical_phone_number)
            .await?;

        let already_added = match by_phone_number {
            None => false,
            Some(other) if other.user_id == user.user_id => true,
            Some(_) => {
                return Err(AntOnTheWebError::ConflictError {
                    msg: "Phone number already exists.",
                })
            }
        };

        already_added
    };

    // Send the SMS containing the one-time password
    if !already_added || (already_added && req.force_send) {
        two_factor::resend_phone_verification_code(
            &dao,
            sms.as_ref(),
            rng.as_ref(),
            &user.user_id,
            &canonical_phone_number,
            code_purpose(&auth, already_added),
        )
        .await?;
    }

    Ok(AntOnTheWebResponse::AddPhoneNumberResponse(
        AddPhoneNumberResponse {
            resolution: match already_added {
                true => AddResolution::AlreadyAdded,
                false => AddResolution::Added,
            },
        },
    ))
}

/// A logged-in user sending a code to a contact not on their account is adding it, from their
/// profile. Every other code is two-factor: signing up, or logging in with a contact they have.
fn code_purpose(auth: &AuthClaims, already_added: bool) -> CodePurpose {
    match (auth.needs_2fa, already_added) {
        (false, false) => CodePurpose::AddContact,
        _ => CodePurpose::TwoFactor,
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddEmailRequest {
    pub email: String,
    pub force_send: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AddEmailResponse {
    pub resolution: AddResolution,
}

async fn add_email(
    auth: AuthClaims,
    State(InnerApiState {
        dao, rng, email, ..
    }): ApiState,
    Json(req): Json<AddEmailRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    // AuthN: Allow weak authentication here because during signup process they need to be able
    // to add an email to get it validated.
    let user = authenticate_weak(&auth, &dao).await?;

    info!("User adding email");

    let canonical_email = {
        let validations = {
            let mut validations: Vec<ValidationMessage> = vec![];

            let canonical_email = match canonicalize_email(&req.email) {
                Ok(phone) => Ok(phone),
                Err(e) => {
                    info!("email {} was invalid: {}", req.email, e);
                    validations.push(ValidationMessage::invalid("email"));
                    Err(())
                }
            };

            match validations.as_slice() {
                &[] => Ok(canonical_email.unwrap()),
                _ => Err(validations),
            }
        };

        validations.map_err(|v| AntOnTheWebError::ValidationError(ValidationError::many(v)))?
    };

    let method = two_factor::VerificationMethod::Email(canonical_email.clone());
    let user = authenticate_or_weak_matching_method(&auth, &dao, &method, user).await?;

    let already_added = {
        let by_email = dao.users.get_one_by_email(&canonical_email).await?;

        match by_email {
            None => false,
            Some(other) if other.user_id == user.user_id => true,
            Some(_) => {
                return Err(AntOnTheWebError::ConflictError {
                    msg: "Email already exists.",
                })
            }
        }
    };

    if !already_added || (already_added && req.force_send) {
        info!("Sending email verification code");
        two_factor::resend_email_verification_code(
            &dao,
            email.as_ref(),
            rng.as_ref(),
            &user.user_id,
            &canonical_email,
            code_purpose(&auth, already_added),
        )
        .await?
    }

    Ok(AntOnTheWebResponse::AddEmailResponse(AddEmailResponse {
        resolution: match already_added {
            true => AddResolution::AlreadyAdded,
            false => AddResolution::Added,
        },
    }))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RemoveContactRequest {
    pub method: VerificationMethod,
}

/// Deletes an email or phone number from the user's account. The user keeps at least one verified
/// contact: with none, a cookie from only their password could finish two-factor with any contact,
/// see [`authenticate_or_weak_matching_method`].
async fn remove_contact(
    auth: AuthClaims,
    State(InnerApiState { dao, .. }): ApiState,
    Json(req): Json<RemoveContactRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let user = authenticate(&auth, &dao).await?;
    let method = canonicalize_method(&req.method)?;

    let on_account = match &method {
        VerificationMethod::Email(e) => user.emails.contains(e),
        VerificationMethod::Phone(p) => user.phone_numbers.contains(p),
    };
    if !on_account {
        return Err(AntOnTheWebError::ValidationError(ValidationError::one(
            ValidationMessage::msg("Not on your account."),
        )));
    }

    let verifications = two_factor::user_is_two_factor_verified(&dao, &user).await?;
    if !verifications.verified.iter().any(|v| *v != method) {
        return Err(AntOnTheWebError::ValidationError(ValidationError::one(
            ValidationMessage::msg("Can't remove your last verified contact."),
        )));
    }

    match &method {
        VerificationMethod::Email(e) => dao.users.remove_email_from_user(&user.user_id, e).await?,
        VerificationMethod::Phone(p) => {
            dao.users
                .remove_phone_number_from_user(&user.user_id, p)
                .await?
        }
    };
    info!("removed {method:?} from user {}", user.user_id);

    // Removing the primary cleared it: another verified contact takes its place.
    if user.primary_contact.as_ref() == Some(&method) {
        if let Some(next) = verifications.verified.iter().find(|v| **v != method) {
            info!("{next:?} is user {}'s primary contact", user.user_id);
            dao.users.set_primary_contact(&user.user_id, next).await?;
        }
    }

    Ok(AntOnTheWebResponse::RemoveContactResponse)
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PrimaryContactRequest {
    pub method: VerificationMethod,
}

/// Makes a verified contact on the user's account the one two-factor sends its code to.
async fn primary_contact(
    auth: AuthClaims,
    State(InnerApiState { dao, .. }): ApiState,
    Json(req): Json<PrimaryContactRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let user = authenticate(&auth, &dao).await?;
    let method = canonicalize_method(&req.method)?;

    let verifications = two_factor::user_is_two_factor_verified(&dao, &user).await?;
    if !verifications.verified.contains(&method)
        || !dao
            .users
            .set_primary_contact(&user.user_id, &method)
            .await?
    {
        return Err(AntOnTheWebError::ValidationError(ValidationError::one(
            ValidationMessage::msg("Not a verified contact on your account."),
        )));
    }
    info!("{method:?} is user {}'s primary contact", user.user_id);

    Ok(AntOnTheWebResponse::PrimaryContactResponse)
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PasswordResetCodeRequest {
    pub method: VerificationMethod,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PasswordResetCodeResponse {
    pub msg: String,
}

/// A contact as the user typed it, canonical, or the validation error naming its field.
fn canonicalize_method(
    method: &VerificationMethod,
) -> Result<VerificationMethod, AntOnTheWebError> {
    match method {
        VerificationMethod::Email(email) => canonicalize_email(email)
            .map(VerificationMethod::Email)
            .map_err(|_| {
                AntOnTheWebError::ValidationError(ValidationError::one(ValidationMessage::invalid(
                    "email",
                )))
            }),
        VerificationMethod::Phone(phone_number) => canonicalize_phone_number(phone_number)
            .map(VerificationMethod::Phone)
            .map_err(|_| {
                AntOnTheWebError::ValidationError(ValidationError::one(ValidationMessage::invalid(
                    "phoneNumber",
                )))
            }),
    }
}

/// The first step in the password reset process, the user submits a contact and receives a
/// one-time code there, if a user verified it.
async fn password_reset_code(
    State(InnerApiState {
        dao,
        rng,
        sms,
        email,
        ..
    }): ApiState,
    Json(req): Json<PasswordResetCodeRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let method = canonicalize_method(&req.method)?;

    let user = match &method {
        VerificationMethod::Email(e) => dao.users.get_one_by_email(e).await?,
        VerificationMethod::Phone(p) => dao.users.get_one_by_phone_number(p).await?,
    };

    let verified_user = match user {
        None => None,
        Some(u) => {
            let verified = match &method {
                VerificationMethod::Email(e) => {
                    dao.verifications.is_email_verified(&u.user_id, e).await?
                }
                VerificationMethod::Phone(p) => {
                    dao.verifications
                        .is_phone_number_verified(&u.user_id, p)
                        .await?
                }
            };
            verified.then_some(u)
        }
    };

    match verified_user {
        None => info!("no user verified {method:?}"),
        Some(u) => {
            let sent = two_factor::resend_verification_code(
                &dao,
                email.as_ref(),
                sms.as_ref(),
                rng.as_ref(),
                &u.user_id,
                &method,
                CodePurpose::PasswordReset,
            )
            .await;

            match sent {
                Ok(_) => Ok(()),
                Err(AntOnTheWebError::InternalServerError { id, err }) => {
                    Err(AntOnTheWebError::InternalServerError { id, err })
                }
                Err(e) => {
                    debug!(
                        "Swallowing validation error in password reset API to prevent leaks: {e:?}"
                    );
                    Ok(())
                }
            }?;
        }
    }

    // Important, return the same response no matter if the user is wrong or right.
    return Ok(AntOnTheWebResponse::PasswordResetCodeResponse(
        PasswordResetCodeResponse {
            msg: "One-time code sent.".to_string(),
        },
    ));
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PasswordResetSecretRequest {
    pub method: VerificationSubmission,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PasswordResetSecretResponse {
    pub secret: String,
}

/// The second step in the password reset process. The user gives a one-time code and the server
/// returns a secret that they can later use alongside their new password to verify.
async fn password_reset_secret(
    State(InnerApiState { dao, .. }): ApiState,
    Json(req): Json<PasswordResetSecretRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    let invalid = || {
        AntOnTheWebError::ValidationError(ValidationError::one(ValidationMessage::msg(
            "Invalid code.",
        )))
    };

    let (method, otp) = match &req.method {
        VerificationSubmission::Email { email, otp } => {
            (VerificationMethod::Email(email.clone()), otp)
        }
        VerificationSubmission::Phone { phone_number, otp } => {
            (VerificationMethod::Phone(phone_number.clone()), otp)
        }
        // Whose primary is unknown without a login: the reset names its contact.
        VerificationSubmission::Primary { .. } => return Err(invalid()),
    };
    let method = canonicalize_method(&method)?;

    let receipt = two_factor::receive_verification_code_for_anyone(&dao, &method, otp).await?;

    let user_id = match receipt {
        VerificationReceipt::Failed => return Err(invalid()),
        VerificationReceipt::Success { user_id } => user_id,
    };

    // A code for a contact the user is still adding proves nothing about their account yet.
    let user = dao
        .users
        .get_one_by_id(&user_id)
        .await?
        .ok_or_else(invalid)?;
    let on_account = match &method {
        VerificationMethod::Email(e) => user.emails.contains(e),
        VerificationMethod::Phone(p) => user.phone_numbers.contains(p),
    };
    if !on_account {
        info!("code for {method:?} is not on user {user_id}'s account");
        return Err(invalid());
    }

    let secret_claims = PasswordResetClaims::new(&user);
    let jwt = encode_jwt(&secret_claims)?;

    return Ok(AntOnTheWebResponse::PasswordResetSecretResponse(
        PasswordResetSecretResponse { secret: jwt },
    ));
}

/// The `aud` of a password reset secret. Auth cookies have none, so neither passes for the other.
const PASSWORD_RESET_AUDIENCE: &str = "password-reset";

#[derive(Debug, Serialize, Deserialize)]
struct PasswordResetClaims {
    /// jwt subject, from the standard
    pub sub: UserId,

    /// jwt expiration (unix seconds timestamp) from the standard
    /// Must be u64 or won't be decodable:
    /// https://docs.rs/jsonwebtoken/latest/src/jsonwebtoken/validation.rs.html#188
    exp: u64,

    /// jwt audience, from the standard, always [`PASSWORD_RESET_AUDIENCE`].
    aud: String,

    /// A hash of the user's password hash when the secret was made. Once the password changes it
    /// no longer matches, so the secret works once.
    password: String,
}

impl PasswordResetClaims {
    pub fn new(user: &User) -> Self {
        Self {
            sub: user.user_id.clone(),
            exp: (Utc::now() + Duration::minutes(15)).timestamp() as u64,
            aud: PASSWORD_RESET_AUDIENCE.to_string(),
            password: ant_library::crypto::make_token_hash(&user.password_hash),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PasswordRequest {
    pub secret: String,
    pub password1: String,
    pub password2: String,
}

/// The third and final step in the password reset process. The user returns the secret and their
/// new password, and the server overwrites that user's password and logs them in.
///
/// The auth claims are optional because if they aren't included, it's a "forgot my password"
/// but if they are, it's just changing your password.
async fn password(
    auth: Option<AuthClaims>,
    cookies: Cookies,
    State(InnerApiState { dao, .. }): ApiState,
    Json(req): Json<PasswordRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    {
        let mut validations: Vec<ValidationMessage> = vec![];
        if req.password1 != req.password2 {
            validations.push(ValidationMessage::new("password", "Passwords must match"));
        }

        validations.append(&mut validate_password(&req.password1));

        if validations.len() > 0 {
            return Err(AntOnTheWebError::ValidationError(ValidationError::many(
                validations,
            )));
        }
    }

    match auth {
        Some(auth) => {
            let user = authenticate(&auth, &dao).await?;

            dao.users
                .overwrite_user_password(&user.user_id, &req.password1)
                .await?;

            return Ok(AntOnTheWebResponse::PasswordResetResponse);
        }

        None => {
            let claims = decode_jwt_for_audience::<PasswordResetClaims>(
                &req.secret,
                PASSWORD_RESET_AUDIENCE,
            )?;

            let user = dao
                .users
                .get_one_by_id(&claims.sub)
                .await?
                .ok_or(AntOnTheWebError::AccessDenied(None))?;

            if claims.password != ant_library::crypto::make_token_hash(&user.password_hash) {
                info!(
                    "password reset secret for {} was already used",
                    user.user_id
                );
                return Err(AntOnTheWebError::AccessDenied(None));
            }

            dao.users
                .overwrite_user_password(&user.user_id, &req.password1)
                .await?;

            // They proved a verified contact and know the new password, what login and
            // two-factor prove.
            cookies.add(make_auth_cookie(user.user_id.clone())?.1);

            return Ok(AntOnTheWebResponse::PasswordResetResponse);
        }
    }
}

fn validate_username(username: &str) -> Vec<ValidationMessage> {
    let mut validations = vec![];

    let username_len = username.len();
    if username_len < 3 || username_len > 16 {
        validations.push(ValidationMessage::new(
            "username",
            "Field must be between 3 and 16 characters.",
        ));
    }

    let username_regex = regex::Regex::new(r"^[a-z0-9]{3,16}$").expect("invalid username regex");
    if !username_regex.is_match(&username) {
        validations.push(ValidationMessage::new(
            "username",
            "Field must contain only lowercase characters (a-z) and numbers (0-9).",
        ));
    }

    return validations;
}

fn validate_password(password: &str) -> Vec<ValidationMessage> {
    let mut validations: Vec<ValidationMessage> = vec![];

    let password_len = password.len();
    if password_len < 8 || password_len > 64 {
        validations.push(ValidationMessage::new(
            "password",
            "Field must be between 8 and 64 characters.",
        ));
    }

    if !password.contains("ant") {
        validations.push(ValidationMessage::new(
            "password",
            "Field must contain the word 'ant'. Please do not reuse a password from another \
             place, you are typing this into a website called typesofants.org, be a little silly.",
        ));
    }

    return validations;
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignupRequest {
    pub username: String,
    pub password: String,
    pub password2: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignupResponse;

async fn signup_request(
    cookies: Cookies,
    State(InnerApiState { dao, .. }): ApiState,
    Json(signup_request): Json<SignupRequest>,
) -> Result<AntOnTheWebResponse, AntOnTheWebError> {
    info!("Validating signup request...");

    let validations = {
        let mut validations: Vec<ValidationMessage> = vec![];

        validations.append(&mut validate_username(&signup_request.username));

        if signup_request.password != signup_request.password2 {
            validations.push(ValidationMessage::new("password", "Passwords must match."));
        }

        validations.append(&mut validate_password(&signup_request.password));

        match validations.as_slice() {
            &[] => Ok(()),
            _ => Err(validations),
        }
    };

    let _ = validations.map_err(|v| AntOnTheWebError::ValidationError(ValidationError::many(v)))?;

    {
        info!("Checking if user already exists...");

        let by_username = dao
            .users
            .get_one_by_user_name(&signup_request.username)
            .await?
            .is_some();

        if by_username {
            return Err(AntOnTheWebError::ConflictError {
                msg: "User already exists.",
            });
        }
    }

    let user = {
        // Make user
        info!("User does not exist, creating...");
        let user = dao
            .users
            .create_user(
                signup_request.username,
                signup_request.password,
                "user".to_string(),
            )
            .await?;
        info!("Created user {}", user.user_id);

        user
    };

    // Make a weak auth token for the user for 2fa routes
    cookies.add(make_weak_auth_cookie(user.user_id.clone())?.1);

    return Ok(AntOnTheWebResponse::SignupResponse(SignupResponse));
}

pub fn routes() -> ApiRoutes {
    let log = axum::middleware::from_fn(ant_library::middleware::print_request_response);
    let redact = axum::middleware::from_fn(ant_library::middleware::redaction);

    let public = Routes::new()
        .post("/subscribe-newsletter", post(subscribe_email))
        .post("/phone-number", post(add_phone_number))
        .post("/email", post(add_email))
        .post("/logout", post(logout))
        .get("/user", get(get_user_by_name))
        .post("/username", post(change_username))
        .post("/remove-contact", post(remove_contact))
        .post("/primary-contact", post(primary_contact))
        .get("/user/{user_name}", get(get_user_by_name))
        .layer(log.clone());

    // redaction() is outermost (runs first) so it sets the extension before
    // print_request_response reads it.
    let sensitive = Routes::new()
        .post("/login", post(login))
        .post("/signup", post(signup_request))
        .post(
            "/verification-attempt",
            post(two_factor_verification_attempt),
        )
        .post("/two-factor-code", post(two_factor_code))
        .post("/password", post(password))
        .post("/password-reset-code", post(password_reset_code))
        .post("/password-reset-secret", post(password_reset_secret))
        .layer(log)
        .layer(redact);

    public.merge_routes(sensitive)
}
