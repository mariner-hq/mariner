//! Library-access authorization — the MAR-033 default-deny grants model.
//!
//! Standard users may only see and stream content in libraries they are
//! explicitly granted (`user_libraries`); admins bypass the grant check.
//! Every content read/stream surface consults [`can_access_library`] so the
//! grants table is enforced server-side — the frontend is never the
//! authorization boundary (ADR-061).
//!
//! Guest share-token flows are a separate authorization path: they scope via
//! the token's `ShareScope` and pass `None` for the viewer, skipping this
//! check — never via a privileged viewer flag.

use crate::services::ServiceError;
use crate::{ItemId, LibraryId, ShowId, UserId};
use mariner_db::models::user_library;
use sqlx::SqlitePool;
use std::collections::HashSet;

/// Whether `user_id` may access `library_id`. Admins always may; standard
/// users need an explicit grant in `user_libraries`. An indexed point lookup
/// (never the user's whole grant set — this runs on the HLS serving path).
pub async fn can_access_library(
    pool: &SqlitePool,
    is_admin: bool,
    user_id: &UserId,
    library_id: &LibraryId,
) -> Result<bool, ServiceError> {
    if is_admin {
        return Ok(true);
    }
    Ok(user_library::exists(pool, user_id.clone(), library_id.clone()).await?)
}

/// The set of libraries `user_id` is explicitly granted access to.
///
/// Callers that know the caller is an admin should skip this and pass an
/// unrestricted filter instead (admins see every library).
pub async fn granted_library_ids(
    pool: &SqlitePool,
    user_id: &UserId,
) -> Result<HashSet<LibraryId>, ServiceError> {
    let ids = user_library::find_for_user(pool, user_id.clone()).await?;
    Ok(ids.into_iter().collect())
}

/// Report `item_id` as not found unless `viewer` may open it.
///
/// The single rule behind every item-level 404: a missing item, an item in a
/// library the viewer has no grant for, and an item above the parental ceiling
/// are indistinguishable to the caller (no existence leak, ADR-061).
pub async fn assert_item_visible(
    pool: &SqlitePool,
    viewer: &crate::services::Viewer,
    item_id: ItemId,
) -> Result<(), ServiceError> {
    let item = mariner_db::models::media_item::find_by_id(pool, item_id.clone()).await?;
    if let Some(user_id) = &viewer.user_id {
        if !can_access_library(pool, viewer.is_admin, user_id, &item.library_id).await? {
            return Err(
                mariner_db::models::ModelError::MediaItemNotFound(item_id.to_string()).into(),
            );
        }
    }
    crate::services::parental::assert_item_viewable(pool, viewer.restriction(), item_id).await?;
    Ok(())
}

/// Report `show_id` as not found unless `viewer` may open it.
///
/// The show-level twin of [`assert_item_visible`]: a missing show, a show in a
/// library the viewer has no grant for, and one above the parental ceiling are
/// indistinguishable to the caller (ADR-061).
pub async fn assert_show_visible(
    pool: &SqlitePool,
    viewer: &crate::services::Viewer,
    show_id: ShowId,
) -> Result<(), ServiceError> {
    let show = mariner_db::models::tv_show::find_by_id(pool, show_id.clone()).await?;
    if let Some(user_id) = &viewer.user_id {
        if !can_access_library(pool, viewer.is_admin, user_id, &show.library_id).await? {
            return Err(mariner_db::models::ModelError::TvShowNotFound(show_id.to_string()).into());
        }
    }
    crate::services::parental::assert_show_viewable(pool, viewer.restriction(), show_id).await?;
    Ok(())
}
