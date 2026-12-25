pub use super::lib::Id as UserId;
use ant_library::crypto::verify_password_hash;
use ant_library::db::ConnectionPool;
use chrono::Duration;
use std::sync::Arc;
use tracing::{debug, info};
use uuid::Uuid;

pub struct VerificationsDao {
    pool: Arc<ConnectionPool>,
}

pub enum VerificationResult {
    /// The user `user_id` has been verified.
    Success { user_id: UserId },

    /// No such verification was in the database
    NoVerificationFound,

    /// The verification attempt was wrong, current count is `attempts`
    Failed { attempts: i32 },
}

/// Contacts a user sent a code to that aren't on their account yet. Each is pending for as long
/// as its code is valid.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PendingContacts {
    pub emails: Vec<String>,
    pub phone_numbers: Vec<String>,
}

impl VerificationsDao {
    pub fn new(pool: Arc<ConnectionPool>) -> Self {
        VerificationsDao { pool }
    }

    /// The user's contacts with a code still out that aren't on their account.
    pub async fn pending_contacts(
        &self,
        user_id: &UserId,
    ) -> Result<PendingContacts, anyhow::Error> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
        select distinct
            verification_method, unique_key
        from
            verification_attempt v
        where
            v.user_id = $1::uuid and
            v.is_cancelled = false and
            v.is_verified = false and
            now() <= v.created_at + (v.expiration_seconds * interval '1 second') and
            not exists (
                select 1 from registered_user_email e
                where v.verification_method = 'email' and
                    e.user_id = v.user_id and e.user_email = v.unique_key
            ) and
            not exists (
                select 1 from registered_user_phone_number p
                where v.verification_method = 'phone' and
                    p.user_id = v.user_id and p.phone_number = v.unique_key
            )
        order by unique_key
        ",
                &[&user_id.0],
            )
            .await?;

        let mut pending = PendingContacts::default();
        for row in rows {
            let contact: String = row.get("unique_key");
            match row.get::<_, Option<&str>>("verification_method") {
                Some("email") => pending.emails.push(contact),
                Some("phone") => pending.phone_numbers.push(contact),
                other => debug!("ignoring a pending {other:?} verification"),
            }
        }

        Ok(pending)
    }

    pub async fn is_phone_number_verified(
        &self,
        user_id: &UserId,
        phone_number: &str,
    ) -> Result<bool, anyhow::Error> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "
        select exists (
            select
                verification_id
            from
                verification_attempt
            where
                user_id = $1::uuid and
                verification_method = 'phone' and
                unique_key = $2 and
                is_verified = true
        )
        ",
                &[&user_id.0, &phone_number],
            )
            .await?;

        // Every two-factor login verifies another code for the same contact, so there can be many.
        Ok(row.get(0))
    }

    pub async fn is_email_verified(
        &self,
        user_id: &UserId,
        email: &str,
    ) -> Result<bool, anyhow::Error> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "
        select exists (
            select
                verification_id
            from
                verification_attempt
            where
                user_id = $1::uuid and
                verification_method = 'email' and
                unique_key = $2 and
                is_verified = true
        )
        ",
                &[&user_id.0, &email],
            )
            .await?;

        // Every two-factor login verifies another code for the same contact, so there can be many.
        Ok(row.get(0))
    }

    /// Cancel all outstanding phone number verifications for a phone number.
    /// Phone numbers are unique, so they only belong to a single user.
    /// This might be done when they click "resend".
    async fn cancel_outstanding_verifications(
        &self,
        method: &str,
        identifier: &str,
    ) -> Result<(), anyhow::Error> {
        let mut con = self.pool.get().await?;
        let t = con.transaction().await?;

        let rows = t
            .execute(
                "
            update verification_attempt
            set
                is_cancelled = true,
                cancelled_at = now()
            where
                verification_method = $1 and
                unique_key = $2 and
                is_cancelled = false and
                is_verified = false and
                now() <= created_at + (expiration_seconds * interval '1 second')
            ",
                &[&method, &identifier],
            )
            .await?;

        if rows > 1 {
            t.rollback().await?;
            return Err(anyhow::Error::msg(format!(
                "Cancelling outstanding {method} verifications updated too many {identifier}"
            )));
        }

        t.commit().await?;

        Ok(())
    }

    /// Cancel all outstanding phone number verifications for a phone number.
    /// Phone numbers are unique, so they only belong to a single user.
    /// This might be done when they click "resend".
    pub async fn cancel_outstanding_phone_number_verifications(
        &self,
        phone_number: &str,
    ) -> Result<(), anyhow::Error> {
        self.cancel_outstanding_verifications("phone", phone_number)
            .await
    }

    /// Cancel all outstanding email verifications for an email address.
    /// Emails are unique, so they only belong to a single user.
    /// This might be done when they click "resend".
    pub async fn cancel_outstanding_email_verifications(
        &self,
        email: &str,
    ) -> Result<(), anyhow::Error> {
        self.cancel_outstanding_verifications("email", email).await
    }

    /// When a user signs up or changes their phone number, create a verification attempt row
    /// in the database for this user and phone number.
    ///
    /// Assumes that there are no ongoing verifications, cancel others before beginning this one.
    ///
    /// Returns the Verification ID.
    async fn start_verification(
        &self,
        user_id: &UserId,
        method: &str,
        identifier: &str,
        expiration: Duration,
        otp: &str,
    ) -> Result<Uuid, anyhow::Error> {
        let mut con = self.pool.get().await?;
        let t = con.transaction().await?;

        let verification_id: Uuid = t
            .query_one(
                "
        insert into verification_attempt
            (user_id, unique_key, verification_method, expiration_seconds, one_time_code)
        values
            ($1::uuid, $2, $3, $4, $5)
        returning verification_id
        ",
                &[
                    &user_id.0,
                    &identifier,
                    &method,
                    &expiration.num_seconds(),
                    &otp,
                ],
            )
            .await?
            .get("verification_id");

        t.commit().await?;

        return Ok(verification_id);
    }

    /// When a user signs up or changes their phone number, create a verification attempt row
    /// in the database for this user and phone number.
    ///
    /// Assumes that there are no ongoing verifications, cancel others before beginning this one.
    ///
    /// Returns the Verification ID.
    pub async fn start_phone_number_verification(
        &self,
        user_id: &UserId,
        phone_number: &str,
        expiration: Duration,
        otp: &str,
    ) -> Result<Uuid, anyhow::Error> {
        self.start_verification(user_id, "phone", phone_number, expiration, otp)
            .await
    }

    /// When a user signs up or changes their phone number, create a verification attempt row
    /// in the database for this user and phone number.
    ///
    /// Assumes that there are no ongoing verifications, cancel others before beginning this one.
    ///
    /// Returns the Verification ID.
    pub async fn start_email_verification(
        &self,
        user_id: &UserId,
        email: &str,
        expiration: Duration,
        otp: &str,
    ) -> Result<Uuid, anyhow::Error> {
        self.start_verification(user_id, "email", email, expiration, otp)
            .await
    }

    /// For a verification request, once the request is sent and there is some unique ID to associate
    /// that came from the SMS/Email provider, save that into the DB.
    pub async fn update_verification_with_send_id(
        &self,
        verification_attempt_id: &Uuid,
        send_id: &str,
    ) -> Result<(), anyhow::Error> {
        self.pool
            .get()
            .await?
            .execute(
                "
        update verification_attempt
        set send_id = $2
        where verification_id = $1",
                &[&verification_attempt_id, &send_id],
            )
            .await?;

        Ok(())
    }

    /// The user_id comes from the weak-auth ATTEMPT, if it exists.
    /// For password-reset 2fa there is not one, so None.
    async fn attempt_verification(
        &self,
        method: &str,
        user_id: Option<&UserId>,
        identifier: &str,
        attempt: &str,
    ) -> Result<VerificationResult, anyhow::Error> {
        let mut con = self.pool.get().await?;
        let t = con.transaction().await?;

        let verification = match user_id.as_ref() {
            None => {
                t.query_opt(
                    "
                    select
                        verification_id, one_time_code
                    from
                        verification_attempt
                    where
                        verification_method = $1 and
                        unique_key = $2 and
                        is_cancelled = false and
                        is_verified = false and
                        now() <= created_at + (expiration_seconds * interval '1 second')
                    ",
                    &[&method, &identifier],
                )
                .await?
            }

            Some(user_id) => {
                t.query_opt(
                    "
                    select
                        verification_id, one_time_code
                    from
                        verification_attempt
                    where
                        verification_method = $1 and
                        unique_key = $2 and
                        user_id = $3 and
                        is_cancelled = false and
                        is_verified = false and
                        now() <= created_at + (expiration_seconds * interval '1 second')
                    ",
                    &[&method, &identifier, &user_id.0],
                )
                .await?
            }
        };

        let row = match verification {
            None => {
                debug!("No unexpired verification for {identifier} found.");
                return Ok(VerificationResult::NoVerificationFound);
            }
            Some(row) => row,
        };

        let otp: String = row.get("one_time_code");
        let verification_id: Uuid = row.get("verification_id");

        info!("comparing attempt for {verification_id}");

        if verify_password_hash(&attempt, &otp).await? {
            info!("otp attempt succeeded, marking {verification_id} as verified");
            let row = t
                .query_one(
                    "
            update verification_attempt
            set
                verification_attempts = verification_attempts + 1,
                is_verified = true,
                verified_at = now()
            where
                verification_id = $1::uuid
            returning user_id
            ",
                    &[&verification_id],
                )
                .await?;

            let user_id: UserId = row.get("user_id");

            t.commit().await?;

            return Ok(VerificationResult::Success { user_id });
        } else {
            info!("otp attempt failed, incrementing row of {verification_id}");
            let attempt_row = t
                .query_one(
                    "
            update verification_attempt
            set
                verification_attempts = verification_attempts + 1
            where
                verification_id = $1::uuid
            returning verification_attempts
            ",
                    &[&verification_id],
                )
                .await?;

            let attempts: i32 = attempt_row.get("verification_attempts");

            t.commit().await?;

            return Ok(VerificationResult::Failed { attempts });
        }
    }

    /// When the user has attempted to verify their phone number, check whether the one-time pad
    /// actually matches what we expect.
    ///
    /// If it is, then updates the row to mark the phone number as verified, and when the verification
    /// happened. Returns `true`.
    ///
    /// If the attempt does not match, returns `false` and the application should ask the user to retry.
    /// Also returns false if there was no verification that matched for those details, or might be expired.
    ///
    /// The `user_id` should be specified where there is a user token, like for adding a new phone number (strong)
    /// or for initial signup (weak), but not required, since it has to support password reset flows.
    pub async fn attempt_phone_number_verification(
        &self,
        user_id: Option<&UserId>,
        phone_number: &str,
        attempt: &str,
    ) -> Result<VerificationResult, anyhow::Error> {
        self.attempt_verification("phone", user_id, phone_number, attempt)
            .await
    }

    /// When the user has attempted to verify their email, check whether the one-time pad
    /// actually matches what we expect.
    ///
    /// If it is, then updates the row to mark the phone number as verified, and when the verification
    /// happened. Returns `true`.
    ///
    /// If the attempt does not match, returns `false` and the application should ask the user to retry.
    /// Also returns false if there was no verification that matched for those details, or might be expired.
    ///
    /// The `user_id` should be specified where there is a user token, like for adding a new email (strong)
    /// or for initial signup (weak), but not required, since it has to support password reset flows.
    pub async fn attempt_email_verification(
        &self,
        user_id: Option<&UserId>,
        email: &str,
        attempt: &str,
    ) -> Result<VerificationResult, anyhow::Error> {
        self.attempt_verification("email", user_id, email, attempt)
            .await
    }
}
