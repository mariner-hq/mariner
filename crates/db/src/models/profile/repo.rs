use super::model::{NewProfile, Profile, UpdateAdminProfile, UpdateProfile};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{ProfileId, UserId};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Insert a profile and return the full row with its generated id.
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewProfile,
) -> Result<Profile, ModelError> {
    let id = ProfileId::new();
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::Profiles,
            columns: vec![
                "id",
                "user_id",
                "display_name",
                "kind",
                "avatar_key",
                "theme_id",
                "max_content_rating",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.user_id.to_string()),
                SqlValue::text(&new.display_name),
                SqlValue::text(new.kind.as_str()),
                SqlValue::opt_text(new.avatar_key.clone()),
                SqlValue::opt_text(new.theme_id.clone()),
                SqlValue::opt_text(new.max_content_rating.clone()),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| {
            if e.is_unique_violation() {
                ModelError::DuplicateProfile(new.user_id.to_string())
            } else {
                ModelError::DatabaseError(e.to_string())
            }
        })?;

    Ok(Profile {
        id,
        user_id: new.user_id.clone(),
        display_name: new.display_name.clone(),
        kind: new.kind,
        avatar_key: new.avatar_key.clone(),
        theme_id: new.theme_id.clone(),
        max_content_rating: new.max_content_rating.clone(),
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

/// Find a profile by id.
pub async fn find_by_id(pool: &SqlitePool, id: ProfileId) -> Result<Profile, ModelError> {
    sqlx::query_as::<_, ProfileRow>(
        "SELECT id, user_id, display_name, kind, avatar_key, theme_id, max_content_rating, \
                created_at, updated_at \
         FROM profiles WHERE id = ?1",
    )
    .bind(id.clone())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .map(Profile::from)
    .ok_or_else(|| ModelError::ProfileNotFound(id.to_string()))
}

/// Every profile.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Profile>, ModelError> {
    sqlx::query_as::<_, ProfileRow>(
        "SELECT id, user_id, display_name, kind, avatar_key, theme_id, max_content_rating, \
                created_at, updated_at \
         FROM profiles",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
    .map(|rows| rows.into_iter().map(Profile::from).collect())
}

/// Find the profile owned by an account.
pub async fn find_by_user_id(pool: &SqlitePool, user_id: UserId) -> Result<Profile, ModelError> {
    sqlx::query_as::<_, ProfileRow>(
        "SELECT id, user_id, display_name, kind, avatar_key, theme_id, max_content_rating, \
                created_at, updated_at \
         FROM profiles WHERE user_id = ?1",
    )
    .bind(user_id.clone())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .map(Profile::from)
    .ok_or_else(|| ModelError::ProfileNotFound(user_id.to_string()))
}

/// Find a profile by id, scoped to its owner. A foreign id resolves to
/// `ProfileNotFound` — not a distinct authorization error, so a caller cannot
/// probe which profile ids exist.
pub async fn find_by_id_for_user(
    pool: &SqlitePool,
    id: ProfileId,
    user_id: UserId,
) -> Result<Profile, ModelError> {
    sqlx::query_as::<_, ProfileRow>(
        "SELECT id, user_id, display_name, kind, avatar_key, theme_id, max_content_rating, \
                created_at, updated_at \
         FROM profiles WHERE id = ?1 AND user_id = ?2",
    )
    .bind(id.clone())
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .map(Profile::from)
    .ok_or_else(|| ModelError::ProfileNotFound(id.to_string()))
}

/// Update the owner-writable fields of a profile.
pub async fn update(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: ProfileId,
    params: &UpdateProfile,
) -> Result<Profile, ModelError> {
    let now = crate::util::now_secs()?;
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Profiles,
            set_columns: vec!["display_name", "avatar_key", "updated_at"],
            set_values: vec![
                SqlValue::text(&params.display_name),
                SqlValue::opt_text(params.avatar_key.clone()),
                SqlValue::integer(now),
            ],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::ProfileNotFound(id.to_string()));
    }
    find_by_id(pool, id).await
}

/// Set or clear the per-user theme override (`None` = system default).
pub async fn update_theme(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: ProfileId,
    theme_id: Option<&str>,
) -> Result<Profile, ModelError> {
    let now = crate::util::now_secs()?;
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Profiles,
            set_columns: vec!["theme_id", "updated_at"],
            set_values: vec![
                SqlValue::opt_text(theme_id.map(str::to_owned)),
                SqlValue::integer(now),
            ],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::ProfileNotFound(id.to_string()));
    }
    find_by_id(pool, id).await
}

/// Clear the theme override on every profile that still names `theme_id`.
///
/// Called when a package is deleted: the pointer has no foreign key (built-in
/// ids are not rows), so the delete path normalizes it explicitly. Returns the
/// number of affected profiles.
pub async fn clear_theme(
    write_actor: &WriteActorHandle,
    theme_id: &str,
) -> Result<u64, ModelError> {
    let now = crate::util::now_secs()?;
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Profiles,
            set_columns: vec!["theme_id", "updated_at"],
            set_values: vec![SqlValue::null(), SqlValue::integer(now)],
            filter_columns: vec!["theme_id"],
            filter_values: vec![SqlValue::text(theme_id)],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Update the admin-controlled fields of a profile (full replace).
pub async fn update_admin(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: ProfileId,
    params: &UpdateAdminProfile,
) -> Result<Profile, ModelError> {
    let now = crate::util::now_secs()?;
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Profiles,
            set_columns: vec![
                "display_name",
                "kind",
                "avatar_key",
                "max_content_rating",
                "updated_at",
            ],
            set_values: vec![
                SqlValue::text(&params.display_name),
                SqlValue::text(params.kind.as_str()),
                SqlValue::opt_text(params.avatar_key.clone()),
                SqlValue::opt_text(params.max_content_rating.clone()),
                SqlValue::integer(now),
            ],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::ProfileNotFound(id.to_string()));
    }
    find_by_id(pool, id).await
}

#[derive(Debug, sqlx::FromRow)]
struct ProfileRow {
    id: ProfileId,
    user_id: UserId,
    display_name: String,
    kind: String,
    avatar_key: Option<String>,
    theme_id: Option<String>,
    max_content_rating: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl From<ProfileRow> for Profile {
    fn from(r: ProfileRow) -> Self {
        Profile {
            id: r.id,
            user_id: r.user_id,
            display_name: r.display_name,
            // Stored tokens are written only through `ProfileKind::as_str`, so
            // an unrecognised value is schema corruption — logged, not guessed.
            kind: crate::profile::parse_stored_kind(&r.kind),
            avatar_key: r.avatar_key,
            theme_id: r.theme_id,
            max_content_rating: r.max_content_rating,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}
