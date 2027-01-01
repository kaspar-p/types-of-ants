pub use super::lib::Id as AntId;
use super::users::UserId;
use crate::{releases::Release, users::User};
use ant_library::db::ConnectionPool;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{fmt::Display, sync::Arc};
use tokio_postgres::{GenericClient, Row};

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AntStatus {
    Unreleased,
    Released(Release),
    Declined,
}

impl Display for AntStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AntStatus::Declined => f.write_str("declined"),
            AntStatus::Released(release) => f.write_fmt(format_args!("released::{}", release)),
            AntStatus::Unreleased => f.write_str("unreleased"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd)]
#[serde(rename_all = "camelCase")]
pub enum Tweeted {
    NotTweeted,
    Tweeted(DateTime<Utc>),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Ant {
    pub ant_id: AntId,
    pub ant_name: String,
    pub hash: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub created_by: UserId,
    pub created_by_username: String,
    pub tweeted: Tweeted,
    pub status: AntStatus,

    /// If the ants were retrieved in the context of a user
    pub favorited_at: Option<DateTime<Utc>>,
}

impl PartialOrd for Ant {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        return self.created_at.partial_cmp(&other.created_at);
    }
}

impl Ord for Ant {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        return self.created_at.cmp(&other.created_at);
    }
}

pub struct AntsDao {
    pool: Arc<ConnectionPool>,
}

/// The release of a row joined to `release`, its `created_at` read as `release_created_at`.
fn row_to_release(row: &Row) -> Release {
    Release {
        release_number: row.get("release_number"),
        release_label: row.get("release_label"),
        created_at: row.get("release_created_at"),
        created_by: UserId(row.get("creator_user_id")),
    }
}

fn row_to_ant(row: &Row) -> Ant {
    let tweeted_at: Option<DateTime<Utc>> = row.get("tweeted_at");
    let ant_content: Option<String> = row.get("ant_content");
    let declined_at: Option<DateTime<Utc>> = row.get("ant_declined_at");

    let status = {
        if ant_content.is_some() {
            AntStatus::Released(row_to_release(row))
        } else if declined_at.is_some() {
            AntStatus::Declined
        } else {
            AntStatus::Unreleased
        }
    };

    let tweeted_status = if tweeted_at.is_some() {
        Tweeted::Tweeted(row.get("tweeted_at"))
    } else {
        Tweeted::NotTweeted
    };

    let content: String = if let Some(name) = row.get("ant_content") {
        name
    } else {
        row.get("suggested_content")
    };

    Ant {
        ant_id: row.get("ant_id"),
        ant_name: content,
        hash: row.get("ant_content_hash"),
        created_at: row.get("created_at"),
        created_by_username: row.get("user_name"),
        created_by: row.get("ant_user_id"),
        status,
        tweeted: tweeted_status,
        favorited_at: row.try_get("favorited_at").unwrap_or(None),
    }
}

impl AntsDao {
    pub async fn new(db: Arc<ConnectionPool>) -> Result<AntsDao, anyhow::Error> {
        Ok(AntsDao { pool: db })
    }

    // Read
    pub async fn get_all(&self) -> anyhow::Result<Vec<Ant>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
            select 
                ant.ant_id, 
                ant.suggested_content,
                ant_release.ant_content, 
                ant_release.ant_content_hash,
                ant_release.release_number,
                ant.created_at,
                registered_user.user_name,
                ant.ant_user_id,
                ant_declined.created_at as ant_declined_at,
                ant_tweeted.created_at as tweeted_at,
                release.release_label,
                release.release_number,
                release.created_at as release_created_at,
                release.creator_user_id
            from 
                ant left join ant_release on ant.ant_id = ant_release.ant_id
                    left join ant_declined on ant.ant_id = ant_declined.ant_id
                    left join ant_tweeted on ant.ant_id = ant_tweeted.ant_id
                    left join registered_user on ant.ant_user_id = registered_user.user_id
                    left join release on ant_release.release_number = release.release_number
            order by ant_release.ant_content_hash nulls first
            ",
                &[],
            )
            .await?;

        Ok(rows.into_iter().map(|row| row_to_ant(&row)).collect())
    }

    pub async fn get_all_with_user_context(&self, user: &User) -> anyhow::Result<Vec<Ant>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
            select 
                ant.ant_id, 
                ant.suggested_content,
                ant_release.ant_content, 
                ant_release.ant_content_hash,
                ant_release.release_number,
                ant.created_at,
                registered_user.user_name,
                ant.ant_user_id,
                ant_declined.created_at as ant_declined_at,
                ant_tweeted.created_at as tweeted_at,
                release.release_label,
                release.release_number,
                release.created_at as release_created_at,
                release.creator_user_id,
                favorite.created_at as favorited_at
            from 
                ant left join ant_release on ant.ant_id = ant_release.ant_id
                    left join ant_declined on ant.ant_id = ant_declined.ant_id
                    left join ant_tweeted on ant.ant_id = ant_tweeted.ant_id
                    left join registered_user on ant.ant_user_id = registered_user.user_id
                    left join release on ant_release.release_number = release.release_number
                    left join favorite on
                        favorite.ant_id = ant.ant_id and favorite.user_id = $1
            order by ant_release.ant_content_hash nulls first
            ",
                &[&user.user_id.0],
            )
            .await?;

        Ok(rows.into_iter().map(|row| row_to_ant(&row)).collect())
    }

    /// Released ants only, read through inner joins instead of every suggestion. With a `user`,
    /// each has when they favorited it.
    pub async fn get_released(&self, user: Option<&UserId>) -> Result<Vec<Ant>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
            select
                ant.ant_id,
                ant.suggested_content,
                ant_release.ant_content,
                ant_release.ant_content_hash,
                ant_release.release_number,
                ant.created_at,
                registered_user.user_name,
                ant.ant_user_id,
                ant_declined.created_at as ant_declined_at,
                ant_tweeted.created_at as tweeted_at,
                release.release_label,
                release.release_number,
                release.created_at as release_created_at,
                release.creator_user_id,
                favorite.created_at as favorited_at
            from
                ant join ant_release on ant.ant_id = ant_release.ant_id
                    join release on ant_release.release_number = release.release_number
                    left join ant_declined on ant.ant_id = ant_declined.ant_id
                    left join ant_tweeted on ant.ant_id = ant_tweeted.ant_id
                    left join registered_user on ant.ant_user_id = registered_user.user_id
                    left join favorite on
                        favorite.ant_id = ant.ant_id and favorite.user_id = $1
            order by ant_release.ant_content_hash nulls first
            ",
                &[&user.map(|u| u.0)],
            )
            .await?;

        Ok(rows.iter().map(row_to_ant).collect())
    }

    /// The latest release and its ants, read together: no release is `None`.
    pub async fn get_latest_released(&self) -> Result<Option<(Release, Vec<Ant>)>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
            with latest as (
                select release_number, release_label, created_at, creator_user_id
                from release
                order by created_at desc
                limit 1
            )
            select
                release.release_number,
                release.release_label,
                release.created_at as release_created_at,
                release.creator_user_id,
                ant.ant_id,
                ant.suggested_content,
                ant_release.ant_content,
                ant_release.ant_content_hash,
                ant.created_at,
                registered_user.user_name,
                ant.ant_user_id,
                ant_declined.created_at as ant_declined_at,
                ant_tweeted.created_at as tweeted_at
            from
                latest as release
                    left join ant_release on ant_release.release_number = release.release_number
                    left join ant on ant.ant_id = ant_release.ant_id
                    left join ant_declined on ant.ant_id = ant_declined.ant_id
                    left join ant_tweeted on ant.ant_id = ant_tweeted.ant_id
                    left join registered_user on ant.ant_user_id = registered_user.user_id
            order by ant_release.ant_content_hash nulls first
            ",
                &[],
            )
            .await?;

        // A release without ants is one row of the release alone.
        Ok(rows.first().map(|first| {
            let ants = rows
                .iter()
                .filter(|row| row.get::<_, Option<uuid::Uuid>>("ant_id").is_some())
                .map(row_to_ant)
                .collect();
            (row_to_release(first), ants)
        }))
    }

    /// Ants neither released nor declined, newest first: `limit` of them after skipping `offset`.
    pub async fn get_unreleased(&self, limit: usize, offset: usize) -> Result<Vec<Ant>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
            select
                ant.ant_id,
                ant.suggested_content,
                ant_release.ant_content,
                ant_release.ant_content_hash,
                ant_release.release_number,
                ant.created_at,
                registered_user.user_name,
                ant.ant_user_id,
                ant_declined.created_at as ant_declined_at,
                ant_tweeted.created_at as tweeted_at,
                release.release_label,
                release.release_number,
                release.created_at as release_created_at,
                release.creator_user_id
            from
                ant left join ant_release on ant.ant_id = ant_release.ant_id
                    left join ant_declined on ant.ant_id = ant_declined.ant_id
                    left join ant_tweeted on ant.ant_id = ant_tweeted.ant_id
                    left join registered_user on ant.ant_user_id = registered_user.user_id
                    left join release on ant_release.release_number = release.release_number
            where
                ant_release.ant_id is null and ant_declined.ant_id is null
            order by ant.created_at desc, ant.ant_id
            limit $1 offset $2
            ",
                &[&i64::try_from(limit)?, &i64::try_from(offset)?],
            )
            .await?;

        Ok(rows.iter().map(row_to_ant).collect())
    }

    /// Declined ants that weren't released after all, most recently declined first: `limit` of
    /// them after skipping `offset`.
    pub async fn get_declined(&self, limit: usize, offset: usize) -> Result<Vec<Ant>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
            select
                ant.ant_id,
                ant.suggested_content,
                ant_release.ant_content,
                ant_release.ant_content_hash,
                ant_release.release_number,
                ant.created_at,
                registered_user.user_name,
                ant.ant_user_id,
                ant_declined.created_at as ant_declined_at,
                ant_tweeted.created_at as tweeted_at,
                release.release_label,
                release.release_number,
                release.created_at as release_created_at,
                release.creator_user_id
            from
                ant join ant_declined on ant.ant_id = ant_declined.ant_id
                    left join ant_release on ant.ant_id = ant_release.ant_id
                    left join ant_tweeted on ant.ant_id = ant_tweeted.ant_id
                    left join registered_user on ant.ant_user_id = registered_user.user_id
                    left join release on ant_release.release_number = release.release_number
            where
                ant_release.ant_id is null
            order by ant_declined.created_at desc, ant.ant_id
            limit $1 offset $2
            ",
                &[&i64::try_from(limit)?, &i64::try_from(offset)?],
            )
            .await?;

        Ok(rows.iter().map(row_to_ant).collect())
    }

    pub async fn get_one_by_id(&self, ant_id: &AntId) -> Result<Option<Ant>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "
            select 
                ant.ant_id, 
                ant.suggested_content,
                ant_release.ant_content, 
                ant_release.ant_content_hash,
                ant_release.release_number,
                ant.created_at,
                registered_user.user_name,
                ant.ant_user_id,
                ant_declined.created_at as ant_declined_at,
                ant_tweeted.created_at as tweeted_at,
                release.release_label,
                release.release_number,
                release.created_at as release_created_at,
                release.creator_user_id
            from 
                ant left join ant_release on ant.ant_id = ant_release.ant_id
                    left join ant_declined on ant.ant_id = ant_declined.ant_id
                    left join ant_tweeted on ant.ant_id = ant_tweeted.ant_id
                    left join registered_user on ant.ant_user_id = registered_user.user_id
                    left join release on ant_release.release_number = release.release_number
            where
                ant.ant_id = $1
            ",
                &[&ant_id.0],
            )
            .await?;

        Ok(rows.first().map(row_to_ant))
    }

    /// The ants `user` favorited, each with when.
    pub async fn get_favorites(&self, user: &UserId) -> Result<Vec<(AntId, DateTime<Utc>)>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "select ant_id, created_at from favorite where user_id = $1",
                &[&user.0],
            )
            .await?;

        Ok(rows
            .iter()
            .map(|row| (AntId(row.get("ant_id")), row.get("created_at")))
            .collect())
    }

    pub async fn is_favorite_ant(
        &self,
        user: &UserId,
        ant: &AntId,
    ) -> Result<Option<DateTime<Utc>>> {
        let con = self.pool.get().await?;

        let favorite_row = con
            .query_opt(
                "
            select user_id, ant_id, created_at
            from favorite
            where
                user_id = $1 and
                ant_id = $2
            limit 1",
                &[&user.0, &ant.0],
            )
            .await?;

        return Ok(favorite_row.map(|r| r.get("created_at")));
    }

    pub async fn favorite_ant(
        &self,
        user: &UserId,
        ant: &AntId,
        at: DateTime<Utc>,
    ) -> Result<DateTime<Utc>> {
        let mut con = self.pool.get().await?;
        let tx = con.transaction().await?;

        let favorited_at: DateTime<Utc> = tx
            .query_one(
                "
        insert into favorite
            (user_id, ant_id, created_at)
        values
            ($1, $2, $3)
        returning created_at
        ",
                &[&user.0, &ant.0, &at],
            )
            .await?
            .get("created_at");

        tx.commit().await?;

        Ok(favorited_at)
    }

    pub async fn unfavorite_ant(&self, user: &UserId, ant: &AntId) -> Result<()> {
        let mut con = self.pool.get().await?;
        let tx = con.transaction().await?;

        let rows = tx
            .execute(
                "
            delete from favorite
            where
                user_id = $1 and
                ant_id = $2
            ",
                &[&user.0, &ant.0],
            )
            .await?;

        if rows != 1 {
            return Err(anyhow::Error::msg(format!(
                "Unexpectedly changed {rows} rows"
            )));
        }

        tx.commit().await?;

        Ok(())
    }

    pub async fn is_ant_declined(&self, ant: &AntId) -> Result<bool> {
        let ant_row = self
            .pool
            .get()
            .await?
            .query_opt(
                "
            select (ant_id, ant_declined_user_id)
            from ant_declined
            where ant_id = $1",
                &[&ant.0],
            )
            .await?;

        Ok(ant_row.is_some())
    }

    // Assumes the ant is not already declined!
    pub async fn decline_ant(&self, user: &UserId, ant: &AntId) -> Result<DateTime<Utc>> {
        let declined_at: DateTime<Utc> = self
            .pool
            .get()
            .await?
            .query_one(
                "
    insert into ant_declined
        (ant_declined_user_id, ant_id)
    values
        ($1, $2)
    returning created_at",
                &[&user.0, &ant.0],
            )
            .await?
            .get("created_at");

        Ok(declined_at)
    }

    pub async fn add_ant_tweet(&self, ant: &AntId) -> Result<Ant> {
        let time = chrono::offset::Utc::now();

        let _ = self
            .pool
            .get()
            .await?
            .execute(
                "
            insert into ant_tweeted
                (ant_id, created_at)
            values
                ($1::uuid, $2::timestamptz)
            limit 1",
                &[&ant.0, &time],
            )
            .await?;

        let mut ant = self
            .get_one_by_id(ant)
            .await?
            .ok_or(anyhow::Error::msg("No such ant."))?;
        ant.tweeted = Tweeted::Tweeted(time);
        Ok(ant)
    }

    pub async fn get_num_released(&self) -> Result<i64> {
        let count = self
            .pool
            .get()
            .await?
            .query_one("select count(ant_id) as cnt from ant_release", &[])
            .await?
            .get("cnt");

        Ok(count)
    }

    /// Up to `limit` released ants' names, in a random order.
    pub async fn get_random_released_names(&self, limit: usize) -> Result<Vec<String>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "select ant_content from ant_release order by random() limit $1",
                &[&i64::try_from(limit)?],
            )
            .await?;

        Ok(rows.iter().map(|r| r.get("ant_content")).collect())
    }

    pub async fn get_all_released(&self) -> Result<Vec<Ant>> {
        self.get_released(None).await
    }

    pub async fn add_unreleased_ant(
        &self,
        ant_suggestion_content: String,
        user_id: UserId,
        username: String,
    ) -> Result<Ant, anyhow::Error> {
        let ant = Ant {
            ant_id: AntId(uuid::Uuid::new_v4()),
            ant_name: ant_suggestion_content,
            hash: None,
            created_at: chrono::offset::Utc::now(),
            created_by: user_id,
            created_by_username: username,
            tweeted: Tweeted::NotTweeted,
            status: AntStatus::Unreleased,
            favorited_at: None,
        };

        insert_unreleased_ant(
            &**self.pool.get().await?,
            &ant.ant_id,
            &ant.ant_name,
            &ant.created_by,
        )
        .await?;

        Ok(ant)
    }

    /// Which of its suggester's ants this one is, counting from 1, every one they suggested by then
    /// whatever became of it.
    pub async fn get_suggestion_number(&self, ant: &AntId) -> Result<i64> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "
            select count(*) as number
            from ant this, ant earlier
            where
                this.ant_id = $1 and
                earlier.ant_user_id = this.ant_user_id and
                earlier.created_at <= this.created_at",
                &[&ant.0],
            )
            .await?;

        Ok(row.get("number"))
    }
}

/// Adds a suggestion, on a connection or in a transaction it's part of.
pub(crate) async fn insert_unreleased_ant(
    client: &impl GenericClient,
    ant_id: &AntId,
    content: &str,
    user_id: &UserId,
) -> Result<()> {
    client
        .execute(
            "
        insert into ant
            (ant_id, suggested_content, ant_user_id)
        values
            ($1::uuid, $2, $3::uuid)",
            &[&ant_id.0, &content, &user_id.0],
        )
        .await?;

    Ok(())
}
