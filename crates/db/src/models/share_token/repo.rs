//! Guest share token repository — typed database access for the share_tokens
//! table.

use super::model::{NewShareToken, ShareScope, ShareToken};
use crate::models::error::ModelError;
use crate::token::TokenHash;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{ItemId, LibraryId, ShareTokenId, UserId};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Insert a new share token. The token must be unique, and the schema CHECK
/// requires exactly one of `library_id` / `item_id` to match the scope; a
/// violation surfaces as a `DatabaseError`.
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewShareToken,
) -> Result<ShareToken, ModelError> {
    let token_hash = TokenHash::from_raw(&new.token);
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::ShareTokens,
            columns: vec![
                "id",
                "token",
                "scope_type",
                "library_id",
                "item_id",
                "created_by",
                "created_at",
                "expires_at",
            ],
            values: vec![
                SqlValue::text(new.id.to_string()),
                SqlValue::text(token_hash.as_str()),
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
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    Ok(ShareToken {
        id: new.id.clone(),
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
/// Deliberately returns the row whether or not it is expired or revoked:
/// validity is decided by `ShareService::validate` so the two rejection reasons
/// stay distinguishable, and callers wanting only active tokens must check the
/// timestamps themselves.
pub async fn find_by_token(
    pool: &SqlitePool,
    token: &str,
) -> Result<Option<ShareToken>, ModelError> {
    let token_hash = TokenHash::from_raw(token);
    sqlx::query_as!(
        ShareTokenRow,
        "SELECT id AS \"id!: ShareTokenId\", scope_type AS \"scope_type!: ShareScope\", \
                library_id AS \"library_id?: LibraryId\", item_id AS \"item_id?: ItemId\", \
                created_by AS \"created_by!: UserId\", created_at AS \"created_at!: i64\", \
                expires_at AS \"expires_at?: i64\", revoked_at AS \"revoked_at?: i64\" \
         FROM share_tokens WHERE token = ?1",
        token_hash.as_str()
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
    .map(|opt| opt.map(|r| r.into()))
}

/// Find a share token row by its opaque management id.
pub async fn find_by_id(
    pool: &SqlitePool,
    id: &ShareTokenId,
) -> Result<Option<ShareToken>, ModelError> {
    sqlx::query_as!(
        ShareTokenRow,
        "SELECT id AS \"id!: ShareTokenId\", scope_type AS \"scope_type!: ShareScope\", \
                library_id AS \"library_id?: LibraryId\", item_id AS \"item_id?: ItemId\", \
                created_by AS \"created_by!: UserId\", created_at AS \"created_at!: i64\", \
                expires_at AS \"expires_at?: i64\", revoked_at AS \"revoked_at?: i64\" \
         FROM share_tokens WHERE id = ?1",
        id.to_string()
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
    .map(|opt| opt.map(|r| r.into()))
}

/// List every token issued by the given admin, newest first — including revoked
/// and expired ones, so the admin sees every outstanding share link.
pub async fn list_by_creator(
    pool: &SqlitePool,
    created_by: UserId,
) -> Result<Vec<ShareToken>, ModelError> {
    sqlx::query_as!(
        ShareTokenRow,
        "SELECT id AS \"id!: ShareTokenId\", scope_type AS \"scope_type!: ShareScope\", \
                library_id AS \"library_id?: LibraryId\", item_id AS \"item_id?: ItemId\", \
                created_by AS \"created_by!: UserId\", created_at AS \"created_at!: i64\", \
                expires_at AS \"expires_at?: i64\", revoked_at AS \"revoked_at?: i64\" \
         FROM share_tokens WHERE created_by = ?1 ORDER BY created_at DESC",
        created_by
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
    .map(|rows| rows.into_iter().map(|r| r.into()).collect())
}

/// Revoke a share token by setting `revoked_at` to now, independently of
/// natural expiry. Idempotent for an already-revoked token, and
/// `ShareTokenNotFound` when no such token exists at all.
pub async fn revoke(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: &ShareTokenId,
) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;

    // GenericUpdate only expresses `col = value` filters, so the original
    // `AND revoked_at IS NULL` guard becomes a read-back first: an already-revoked
    // token stays untouched (idempotent) and a missing token is a hard NotFound.
    match find_by_id(pool, id).await? {
        None => Err(ModelError::ShareTokenNotFound(id.to_string())),
        Some(existing) if existing.revoked_at.is_some() => Ok(()),
        Some(_) => {
            let (tx, rx) = oneshot::channel();
            write_actor
                .send_high(WriteCommand::GenericUpdate {
                    table: TableName::ShareTokens,
                    set_columns: vec!["revoked_at"],
                    set_values: vec![SqlValue::integer(now)],
                    filter_columns: vec!["id"],
                    filter_values: vec![SqlValue::text(id.to_string())],
                    reply: tx,
                })
                .await
                .map_err(ModelError::from)?;
            rx.await
                .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
                .map_err(ModelError::from)?;
            Ok(())
        }
    }
}

/// Hard-delete a share token — revocation keeps the row for the admin's
/// oversight view, delete forgets the link ever existed.
/// `ShareTokenNotFound` when no such token exists at all.
pub async fn delete(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: &ShareTokenId,
) -> Result<(), ModelError> {
    match find_by_id(pool, id).await? {
        None => Err(ModelError::ShareTokenNotFound(id.to_string())),
        Some(_) => {
            let (tx, rx) = oneshot::channel();
            write_actor
                .send_high(WriteCommand::GenericDelete {
                    table: TableName::ShareTokens,
                    filter_columns: vec!["id"],
                    filter_values: vec![SqlValue::text(id.to_string())],
                    reply: tx,
                })
                .await
                .map_err(ModelError::from)?;
            rx.await
                .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
                .map_err(ModelError::from)?;
            Ok(())
        }
    }
}

#[derive(Debug)]
struct ShareTokenRow {
    id: ShareTokenId,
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
            id: r.id,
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
