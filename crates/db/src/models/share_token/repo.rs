//! Guest share token repository — typed database access for the share_tokens
//! table.

use super::model::{NewShareToken, ShareScope, ShareToken};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{ItemId, LibraryId, UserId};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Insert a new share token. The token must be unique (PRIMARY KEY in the
/// table). The schema-level CHECK enforces that exactly one of `library_id` /
/// `item_id` is set for the token's scope — a violation surfaces as a
/// `DatabaseError` from the constraint.
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewShareToken,
) -> Result<ShareToken, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::ShareTokens,
            columns: vec![
                "token",
                "scope_type",
                "library_id",
                "item_id",
                "created_by",
                "created_at",
                "expires_at",
            ],
            values: vec![
                SqlValue::text(&new.token),
                SqlValue::text(new.scope.as_str()),
                match &new.library_id {
                    Some(id) => SqlValue::text(id.to_string()),
                    None => SqlValue::null(),
                },
                match &new.item_id {
                    Some(id) => SqlValue::text(id.to_string()),
                    None => SqlValue::null(),
                },
                SqlValue::text(new.created_by.to_string()),
                SqlValue::integer(new.created_at),
                match new.expires_at {
                    Some(v) => SqlValue::integer(v),
                    None => SqlValue::null(),
                },
            ],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(ShareToken {
        token: new.token.clone(),
        scope: new.scope,
        library_id: new.library_id.clone(),
        item_id: new.item_id.clone(),
        created_by: new.created_by.clone(),
        created_at: new.created_at,
        expires_at: new.expires_at,
        revoked_at: None,
    })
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

/// Revoke a share token: set `revoked_at` to now. Revocation is independent
/// of natural expiry; an admin can kill a link immediately.
///
/// Idempotent for tokens that are already revoked (a second revoke succeeds).
/// Returns `ShareTokenNotFound` when no such token exists at all.
pub async fn revoke(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    token: &str,
) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;

    // GenericUpdate only expresses `col = value` filters, so the original
    // `AND revoked_at IS NULL` guard is preserved with a read-back first: an
    // already-revoked token stays untouched (idempotent), and a missing token
    // is a hard NotFound.
    match find_by_token(pool, token).await? {
        None => Err(ModelError::ShareTokenNotFound(token.to_owned())),
        Some(existing) if existing.revoked_at.is_some() => Ok(()),
        Some(_) => {
            let (tx, rx) = oneshot::channel();
            write_actor
                .send_high(WriteCommand::GenericUpdate {
                    table: TableName::ShareTokens,
                    set_columns: vec!["revoked_at"],
                    set_values: vec![SqlValue::integer(now)],
                    filter_columns: vec!["token"],
                    filter_values: vec![SqlValue::text(token)],
                    reply: tx,
                })
                .await
                .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
            rx.await
                .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
                .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
            Ok(())
        }
    }
}

/// Hard-delete a share token — removes the row entirely (revocation keeps the
/// row for the admin's oversight view; delete forgets the link ever existed).
/// Returns `ShareTokenNotFound` when no such token exists at all.
pub async fn delete(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    token: &str,
) -> Result<(), ModelError> {
    match find_by_token(pool, token).await? {
        None => Err(ModelError::ShareTokenNotFound(token.to_owned())),
        Some(_) => {
            let (tx, rx) = oneshot::channel();
            write_actor
                .send_high(WriteCommand::GenericDelete {
                    table: TableName::ShareTokens,
                    filter_columns: vec!["token"],
                    filter_values: vec![SqlValue::text(token)],
                    reply: tx,
                })
                .await
                .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
            rx.await
                .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
                .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
            Ok(())
        }
    }
}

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
