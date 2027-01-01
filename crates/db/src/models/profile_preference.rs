//! Profile-preference model — the DB layer of the preference registry.
//!
//! One row per persisted preference. Writes go through the WriteActor's
//! generic commands (upsert conflicts on `(profile_id, key)`); reads are plain
//! pool queries.

use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{ProfileId, UserId};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// A persisted profile preference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfilePreference {
    pub profile_id: ProfileId,
    pub key: String,
    /// JSON-encoded value.
    pub value: String,
    pub updated_at: i64,
}

/// Read a related pair in one snapshot, including defaults-only viewers.
pub async fn pair_for_user(
    pool: &SqlitePool,
    user: &UserId,
    first: &str,
    second: &str,
) -> Result<(Option<String>, Option<String>), ModelError> {
    let row = sqlx::query!(
        r#"SELECT a.value AS "first?: String", b.value AS "second?: String"
           FROM profiles p
           LEFT JOIN profile_preferences a ON a.profile_id = p.id AND a.key = ?2
           LEFT JOIN profile_preferences b ON b.profile_id = p.id AND b.key = ?3
           WHERE p.user_id = ?1"#,
        user,
        first,
        second
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| (r.first, r.second)).unwrap_or_default())
}

/// Every persisted preference for a profile.
pub async fn find_all_for_profile(
    pool: &SqlitePool,
    profile_id: ProfileId,
) -> Result<Vec<ProfilePreference>, ModelError> {
    sqlx::query_as!(
        ProfilePreferenceRow,
        "SELECT profile_id AS \"profile_id!: ProfileId\", \
                key AS \"key!: String\", \
                value AS \"value!: String\", \
                updated_at AS \"updated_at!: i64\" \
         FROM profile_preferences WHERE profile_id = ?1",
        profile_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
    .map(|rows| rows.into_iter().map(Into::into).collect())
}

/// A single persisted preference, if present.
pub async fn find_by_key(
    pool: &SqlitePool,
    profile_id: ProfileId,
    key: &str,
) -> Result<Option<ProfilePreference>, ModelError> {
    sqlx::query_as!(
        ProfilePreferenceRow,
        "SELECT profile_id AS \"profile_id!: ProfileId\", \
                key AS \"key!: String\", \
                value AS \"value!: String\", \
                updated_at AS \"updated_at!: i64\" \
         FROM profile_preferences WHERE profile_id = ?1 AND key = ?2",
        profile_id,
        key
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
    .map(|row| row.map(Into::into))
}

/// Insert or replace a preference (conflicts on `(profile_id, key)`).
pub async fn upsert(
    write_actor: &WriteActorHandle,
    profile_id: ProfileId,
    key: &str,
    value: &str,
    updated_at: i64,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpsert {
            table: TableName::ProfilePreferences,
            columns: vec!["profile_id", "key", "value", "updated_at"],
            values: vec![
                SqlValue::text(profile_id.to_string()),
                SqlValue::text(key),
                SqlValue::text(value),
                SqlValue::integer(updated_at),
            ],
            conflict_columns: vec!["profile_id", "key"],
            update_columns: vec!["value", "updated_at"],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

/// Delete a preference. Idempotent — `Ok()` whether or not a row existed.
pub async fn delete(
    write_actor: &WriteActorHandle,
    profile_id: ProfileId,
    key: &str,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::ProfilePreferences,
            filter_columns: vec!["profile_id", "key"],
            filter_values: vec![SqlValue::text(profile_id.to_string()), SqlValue::text(key)],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
struct ProfilePreferenceRow {
    profile_id: ProfileId,
    key: String,
    value: String,
    updated_at: i64,
}

impl From<ProfilePreferenceRow> for ProfilePreference {
    fn from(r: ProfilePreferenceRow) -> Self {
        ProfilePreference {
            profile_id: r.profile_id,
            key: r.key,
            value: r.value,
            updated_at: r.updated_at,
        }
    }
}
