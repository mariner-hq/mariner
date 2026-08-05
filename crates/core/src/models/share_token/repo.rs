//! Guest share token repository — typed database access for the share_tokens
//! table (MAR-036).

use super::model::{NewShareToken, ShareScope, ShareToken};
use crate::domain::{ItemId, LibraryId, UserId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// Insert a new share token. The token must be unique (PRIMARY KEY in the
/// table). The schema-level CHECK enforces that exactly one of `library_id` /
/// `item_id` is set for the token's scope — a violation surfaces as a
/// `DatabaseError` from the constraint.
pub async fn insert(pool: &SqlitePool, new: &NewShareToken) -> Result<ShareToken, ModelError> {
    sqlx::query_as::<_, ShareTokenRow>(
        "INSERT INTO share_tokens \
            (token, scope_type, library_id, item_id, created_by, created_at, expires_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         RETURNING token, scope_type, library_id, item_id, created_by, created_at, \
                   expires_at, revoked_at",
    )
    .bind(&new.token)
    .bind(new.scope.as_str())
    .bind(&new.library_id)
    .bind(&new.item_id)
    .bind(&new.created_by)
    .bind(new.created_at)
    .bind(new.expires_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
    .map(|r| r.into())
}

/// Find a share token by its value.
///
/// Deliberately returns the row **whether or not** it is expired or revoked —
/// validity (revocation-vs-expiry) is decided by `ShareService::validate`, so
/// the two rejection reasons stay distinguishable for the caller. Callers
/// that want only active tokens must apply the expiry/revocation check
/// themselves.
pub async fn find_by_token(
    pool: &SqlitePool,
    token: &str,
) -> Result<Option<ShareToken>, ModelError> {
    sqlx::query_as::<_, ShareTokenRow>(
        "SELECT token, scope_type, library_id, item_id, created_by, created_at, \
                expires_at, revoked_at \
         FROM share_tokens WHERE token = ?1",
    )
    .bind(token)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
    .map(|opt| opt.map(|r| r.into()))
}

/// List every token issued by the given admin, newest first — including
/// revoked and expired ones, so the admin has a full view of outstanding
/// share links.
pub async fn list_by_creator(
    pool: &SqlitePool,
    created_by: UserId,
) -> Result<Vec<ShareToken>, ModelError> {
    sqlx::query_as::<_, ShareTokenRow>(
        "SELECT token, scope_type, library_id, item_id, created_by, created_at, \
                expires_at, revoked_at \
         FROM share_tokens WHERE created_by = ?1 ORDER BY created_at DESC",
    )
    .bind(created_by)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
    .map(|rows| rows.into_iter().map(|r| r.into()).collect())
}

/// Revoke a share token: set `revoked_at` to now (MAR-036 — revocation is
/// independent of natural expiry; an admin can kill a link immediately).
///
/// Idempotent for tokens that are already revoked (a second revoke succeeds).
/// Returns `ShareTokenNotFound` when no such token exists at all.
pub async fn revoke(pool: &SqlitePool, token: &str) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;

    let affected = sqlx::query(
        "UPDATE share_tokens SET revoked_at = ?2 WHERE token = ?1 AND revoked_at IS NULL",
    )
    .bind(token)
    .bind(now)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .rows_affected();

    if affected == 0 {
        // Either the token does not exist, or it was already revoked. Both
        // are resolved with one more lookup so the errors stay distinct.
        match find_by_token(pool, token).await? {
            Some(_) => Ok(()), // already revoked — idempotent
            None => Err(ModelError::ShareTokenNotFound(token.to_owned())),
        }
    } else {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Internal row type for sqlx::query_as.
// ---------------------------------------------------------------------------

#[derive(Debug, sqlx::FromRow)]
struct ShareTokenRow {
    token: String,
    scope_type: ShareScope,
    library_id: Option<LibraryId>,
    item_id: Option<ItemId>,
    created_by: UserId,
    created_at: i64,
    expires_at: Option<i64>,
    revoked_at: Option<i64>,
}

impl From<ShareTokenRow> for ShareToken {
    fn from(r: ShareTokenRow) -> Self {
        ShareToken {
            token: r.token,
            scope: r.scope_type,
            library_id: r.library_id,
            item_id: r.item_id,
            created_by: r.created_by,
            created_at: r.created_at,
            expires_at: r.expires_at,
            revoked_at: r.revoked_at,
        }
    }
}
