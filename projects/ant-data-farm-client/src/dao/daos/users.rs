pub use super::lib::Id as UserId;
use crate::dao::dao_trait::DaoTrait;
use ant_library::db::ConnectionPool;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio_postgres::Row;
use tracing::{debug, info};
use uuid::Uuid;

#[derive(Debug, Serialize, Deserialize, Hash, Eq, PartialEq)]
pub struct Email(String);

/// An email or phone number, a way to reach the user.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum VerificationMethod {
    #[serde(rename = "email")]
    Email(String),
    #[serde(rename = "phone")]
    Phone(String),
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct User {
    #[serde(rename = "userId")]
    pub user_id: UserId,

    pub username: String,

    #[serde(rename = "phoneNumbers")]
    pub phone_numbers: Vec<String>,

    #[serde(skip)]
    pub password_hash: String,

    pub emails: Vec<String>,

    #[serde(with = "chrono::serde::ts_seconds")]
    pub joined: DateTime<Utc>,

    #[serde(rename = "roleName")]
    pub role_name: String,

    /// The verified contact two-factor sends its code to unasked, one of `emails` or
    /// `phone_numbers`.
    #[serde(rename = "primaryContact")]
    pub primary_contact: Option<VerificationMethod>,
}

pub struct UsersDao {
    pool: Arc<ConnectionPool>,
    /// The anonymous user every visitor without an account is, read once.
    nobody: tokio::sync::OnceCell<User>,
}

fn row_to_user(user_row: &Row) -> User {
    User {
        user_id: user_row.get("user_id"),
        username: user_row.get("user_name"),
        password_hash: user_row.get("password_hash"),
        joined: user_row.get("user_joined"),
        role_name: user_row.get("role_name"),
        phone_numbers: user_row.get("phone_numbers"),
        emails: user_row.get("emails"),
        primary_contact: match (
            user_row.get::<_, Option<String>>("primary_email"),
            user_row.get::<_, Option<String>>("primary_phone_number"),
        ) {
            (Some(email), _) => Some(VerificationMethod::Email(email)),
            (None, Some(phone_number)) => Some(VerificationMethod::Phone(phone_number)),
            (None, None) => None,
        },
    }
}

#[async_trait::async_trait]
impl DaoTrait<UsersDao, User> for UsersDao {
    async fn new(pool: Arc<ConnectionPool>) -> Result<UsersDao, anyhow::Error> {
        Ok(UsersDao {
            pool,
            nobody: tokio::sync::OnceCell::new(),
        })
    }

    async fn get_one_by_id(&self, user_id: &UserId) -> Result<Option<User>, anyhow::Error> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "select * from registered_user_with_contacts where user_id = $1 limit 1;",
                &[&user_id.0],
            )
            .await?;
        Ok(row.as_ref().map(row_to_user))
    }

    async fn get_all(&self) -> Result<Vec<User>, anyhow::Error> {
        let rows = self
            .pool
            .get()
            .await?
            .query("select * from registered_user_with_contacts;", &[])
            .await?;
        Ok(rows.iter().map(row_to_user).collect())
    }
}

impl UsersDao {
    /// Create a user in the database, the user_name, phone_number, or email should not already be taken
    /// or else the transaction will fail.
    pub async fn create_user(
        &self,
        username: String,
        password: String,
        role: String,
    ) -> Result<User, anyhow::Error> {
        info!("Creating user '{}'", username);

        let mut con = self.pool.get().await?;
        let t = con.transaction().await?;

        let password_hash = ant_library::crypto::make_password_hash(&password).await?;

        let role_id: Uuid = t
            .query(
                "select role_id from user_role where role_name = $1 limit 1;",
                &[&role],
            )
            .await?
            .first()
            .expect(format!("Could not find ID for role {role}").as_str())
            .get("role_id");

        t.execute(
            "
        insert into registered_user
            (user_name, password_hash, role_id)
        values ($1, $2, $3::uuid);",
            &[&username, &password_hash, &role_id],
        )
        .await?;

        let user_id: Uuid = t
            .query(
                "select user_id from registered_user where user_name = $1 limit 1;",
                &[&username],
            )
            .await?
            .first()
            .expect("No user_id for user we just created.")
            .get("user_id");

        let user = User {
            username: username.to_string(),
            emails: vec![],
            phone_numbers: vec![],
            password_hash,
            user_id: UserId(user_id),
            joined: chrono::offset::Utc::now(),
            role_name: role,
            primary_contact: None,
        };

        t.commit().await?;

        return Ok(user);
    }

    pub async fn change_user_role(
        &self,
        user_id: &UserId,
        role_name: &str,
    ) -> Result<(), anyhow::Error> {
        self.pool
            .get()
            .await?
            .query_one(
                "
        update registered_user
        set
            role_id = (select role_id from user_role where role_name = $1)
        where
            user_id = $2
        returning role_id
        ;",
                &[&role_name, &user_id.0],
            )
            .await?;

        Ok(())
    }

    pub async fn overwrite_user_password(
        &self,
        user_id: &UserId,
        new_password: &str,
    ) -> Result<(), anyhow::Error> {
        let con = self.pool.get().await?;
        let password_hash = ant_library::crypto::make_password_hash(new_password).await?;

        con.query_one(
            "
        update registered_user
        set
            password_hash = $1,
            updated_at = now()
        where
            user_id = $2::uuid
        returning user_id
        ",
            &[&password_hash, &user_id.0],
        )
        .await?;

        Ok(())
    }

    pub async fn add_phone_number_to_user(
        &self,
        user_id: &UserId,
        phone_number: &str,
    ) -> Result<(), anyhow::Error> {
        let res_affected = self
            .pool
            .get()
            .await?
            .execute(
                "
                insert into
                registered_user_phone_number
                    (user_id, phone_number)
                values
                    ($1::uuid, $2)
                limit 1",
                &[&user_id.0, &phone_number],
            )
            .await?;

        if res_affected != 1 {
            debug!("SQL insert for user email failed!");
            return Err(anyhow::Error::msg("More than 1 affected"));
        }
        Ok(())
    }

    pub async fn change_username(
        &self,
        user_id: &UserId,
        new_username: &str,
    ) -> Result<(), anyhow::Error> {
        let mut con = self.pool.get().await?;
        let tx = con.transaction().await?;

        let affected = tx
            .execute(
                "update registered_user
                set
                    user_name = $1,
                    updated_at = now()
                where user_id = $2::uuid",
                &[&new_username, &user_id.0],
            )
            .await?;

        if affected != 1 {
            debug!("SQL update for new user_name failed!");
            tx.rollback().await?;
            return Err(anyhow::Error::msg("More than 1 affected"));
        }

        tx.commit().await?;

        Ok(())
    }

    pub async fn add_email_to_user(
        &self,
        user_id: &UserId,
        email: &str,
    ) -> Result<(), anyhow::Error> {
        let mut con = self.pool.get().await?;
        let tx = con.transaction().await?;

        let res_affected = tx
            .execute(
                "
                insert into
                registered_user_email
                    (user_id, user_email)
                values
                    ($1::uuid, $2)
                limit 1",
                &[&user_id.0, &email],
            )
            .await?;

        if res_affected != 1 {
            debug!("SQL insert for user email failed!");
            tx.rollback().await?;
            return Err(anyhow::Error::msg("More than 1 affected"));
        }

        tx.commit().await?;

        Ok(())
    }

    /// Makes a contact on the user's account the one two-factor sends its code to, in place of any
    /// other. False if it isn't on their account.
    pub async fn set_primary_contact(
        &self,
        user_id: &UserId,
        contact: &VerificationMethod,
    ) -> Result<bool, anyhow::Error> {
        let (email, phone_number) = match contact {
            VerificationMethod::Email(e) => (Some(e.as_str()), None),
            VerificationMethod::Phone(p) => (None, Some(p.as_str())),
        };

        // The foreign keys refuse a contact not on the account with an error: checking first
        // makes it a plain "not updated".
        let updated = self
            .pool
            .get()
            .await?
            .execute(
                "update registered_user u
                set
                    primary_email = $2,
                    primary_phone_number = $3,
                    updated_at = now()
                where
                    u.user_id = $1::uuid and (
                        exists (
                            select 1 from registered_user_email e
                            where e.user_id = u.user_id and e.user_email = $2
                        ) or
                        exists (
                            select 1 from registered_user_phone_number p
                            where p.user_id = u.user_id and p.phone_number = $3
                        )
                    )",
                &[&user_id.0, &email, &phone_number],
            )
            .await?;

        Ok(updated == 1)
    }

    /// Deletes an email from the user's account. False if it wasn't on it.
    pub async fn remove_email_from_user(
        &self,
        user_id: &UserId,
        email: &str,
    ) -> Result<bool, anyhow::Error> {
        let removed = self
            .pool
            .get()
            .await?
            .execute(
                "delete from registered_user_email where user_id = $1::uuid and user_email = $2",
                &[&user_id.0, &email],
            )
            .await?;

        Ok(removed == 1)
    }

    /// Deletes a phone number from the user's account. False if it wasn't on it.
    pub async fn remove_phone_number_from_user(
        &self,
        user_id: &UserId,
        phone_number: &str,
    ) -> Result<bool, anyhow::Error> {
        let removed = self
            .pool
            .get()
            .await?
            .execute(
                "delete from registered_user_phone_number
                where user_id = $1::uuid and phone_number = $2",
                &[&user_id.0, &phone_number],
            )
            .await?;

        Ok(removed == 1)
    }

    pub async fn get_one_by_email(&self, email: &str) -> Result<Option<User>, anyhow::Error> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "select * from registered_user_with_contacts where $1 = any(emails) limit 1;",
                &[&email],
            )
            .await?;
        Ok(row.as_ref().map(row_to_user))
    }

    pub async fn get_one_by_phone_number(
        &self,
        phone_number: &str,
    ) -> Result<Option<User>, anyhow::Error> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "select * from registered_user_with_contacts where $1 = any(phone_numbers) limit 1;",
                &[&phone_number],
            )
            .await?;
        Ok(row.as_ref().map(row_to_user))
    }

    /// The "nobody" user, anyone without an account, read from the database once.
    pub async fn get_nobody(&self) -> Result<User, anyhow::Error> {
        let nobody = self
            .nobody
            .get_or_try_init(|| async {
                self.get_one_by_user_name("nobody")
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("no 'nobody' user"))
            })
            .await?;
        Ok(nobody.clone())
    }

    pub async fn get_one_by_user_name(
        &self,
        username: &str,
    ) -> Result<Option<User>, anyhow::Error> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "select * from registered_user_with_contacts where user_name = $1 limit 1;",
                &[&username],
            )
            .await?;
        Ok(row.as_ref().map(row_to_user))
    }
}
