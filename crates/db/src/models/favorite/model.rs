//! Favorite data types; the repository lives in the sibling [`repo`] module.

use crate::{ItemId, UserFavoriteId, UserId};

/// A watchlist entry — a (user, media item) pair.
///
/// A favorite has no identity beyond that pair, so unlike a collection both
/// foreign keys cascade on delete.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct UserFavorite {
    pub id: UserFavoriteId,
    pub user_id: UserId,
    pub media_item_id: ItemId,
    pub created_at: i64,
}
