//! Data types for user favorites (ADR-023: this module holds types only; the
//! repository lives in the sibling [`repo`] module).

use crate::domain::{ItemId, UserFavoriteId, UserId};

/// A single watchlist entry — a (user, media item) pair.
///
/// A favorite is purely a marker with no identity of its own beyond the
/// (user, item) pair, so unlike a [`Collection`](crate::models::Collection)
/// both foreign keys cascade on delete (MAR-022).
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct UserFavorite {
    pub id: UserFavoriteId,
    pub user_id: UserId,
    pub media_item_id: ItemId,
    pub created_at: i64,
}
