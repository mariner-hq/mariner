//! Library-access authorization — the default-deny grants model. Standard users
//! see only libraries explicitly granted in `user_libraries`; admins bypass the
//! check, and every content surface enforces it server-side.
//!
//! Guest share-token flows scope via the token's `ShareScope` and pass `None`
//! for the viewer, skipping this check — never a privileged viewer flag.

use crate::services::ServiceError;
use crate::{ItemId, LibraryId, SeasonId, ShowId, UserId};
use mariner_db::models::{media_item, tv_season, tv_show, user_library};
use sqlx::SqlitePool;
use std::collections::HashSet;

/// Admins always may; standard users need an explicit grant. An indexed point
/// lookup, since this runs on the HLS serving path.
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

/// The libraries `user_id` is explicitly granted. Admin-aware callers should
/// pass an unrestricted filter instead.
pub async fn granted_library_ids(
    pool: &SqlitePool,
    user_id: &UserId,
) -> Result<HashSet<LibraryId>, ServiceError> {
    let ids = user_library::find_for_user(pool, user_id.clone()).await?;
    Ok(ids.into_iter().collect())
}

/// The single rule behind every item-level 404: a missing item, an ungranted
/// library, and one above the parental ceiling are indistinguishable.
pub async fn assert_item_visible(
    pool: &SqlitePool,
    viewer: &crate::services::Viewer,
    item_id: ItemId,
) -> Result<(), ServiceError> {
    let item = mariner_db::models::media_item::find_by_id(pool, item_id.clone()).await?;
    if let Some(user_id) = &viewer.user_id
        && !can_access_library(pool, viewer.is_admin, user_id, &item.library_id).await?
    {
        return Err(mariner_db::models::ModelError::MediaItemNotFound(item_id.to_string()).into());
    }
    crate::services::parental::assert_item_viewable(pool, viewer.restriction(), item_id).await?;
    Ok(())
}

/// The grant axis alone, for surfaces that apply the parental gate separately
/// (image proxy, metadata overrides, trickplay).
pub async fn assert_item_grant(
    pool: &SqlitePool,
    item_id: ItemId,
    is_admin: bool,
    user_id: &UserId,
) -> Result<(), ServiceError> {
    if is_admin {
        return Ok(());
    }
    let item = media_item::find_by_id(pool, item_id.clone()).await?;
    if !can_access_library(pool, is_admin, user_id, &item.library_id).await? {
        return Err(mariner_db::models::ModelError::MediaItemNotFound(item_id.to_string()).into());
    }
    Ok(())
}

pub async fn assert_show_grant(
    pool: &SqlitePool,
    show_id: ShowId,
    is_admin: bool,
    user_id: &UserId,
) -> Result<(), ServiceError> {
    if is_admin {
        return Ok(());
    }
    let show = tv_show::find_by_id(pool, show_id.clone()).await?;
    if !can_access_library(pool, is_admin, user_id, &show.library_id).await? {
        return Err(mariner_db::models::ModelError::TvShowNotFound(show_id.to_string()).into());
    }
    Ok(())
}

pub async fn assert_season_grant(
    pool: &SqlitePool,
    season_id: SeasonId,
    is_admin: bool,
    user_id: &UserId,
) -> Result<(), ServiceError> {
    if is_admin {
        return Ok(());
    }
    let season = tv_season::find_by_id(pool, season_id.clone()).await?;
    let show = tv_show::find_by_id(pool, season.show_id).await?;
    if !can_access_library(pool, is_admin, user_id, &show.library_id).await? {
        return Err(mariner_db::models::ModelError::TvSeasonNotFound(season_id.to_string()).into());
    }
    Ok(())
}

/// The show-level twin of [`assert_item_visible`]: a missing show, an ungranted
/// library, and one above the parental ceiling are indistinguishable.
pub async fn assert_show_visible(
    pool: &SqlitePool,
    viewer: &crate::services::Viewer,
    show_id: ShowId,
) -> Result<(), ServiceError> {
    let show = mariner_db::models::tv_show::find_by_id(pool, show_id.clone()).await?;
    if let Some(user_id) = &viewer.user_id
        && !can_access_library(pool, viewer.is_admin, user_id, &show.library_id).await?
    {
        return Err(mariner_db::models::ModelError::TvShowNotFound(show_id.to_string()).into());
    }
    crate::services::parental::assert_show_viewable(pool, viewer.restriction(), show_id).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        seed_library, seed_media_item, seed_tv_season, seed_tv_show, seed_user, test_db,
    };
    use mariner_types::LibraryType;

    #[tokio::test]
    async fn item_grant_denies_ungranted_and_admits_granted_or_admin() {
        let db = test_db().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/m/a.mkv").await;
        let user = seed_user(&db.handle, "viewer", false).await;

        assert!(
            assert_item_grant(&db.pool, item.id.clone(), false, &user.id)
                .await
                .is_err(),
            "ungranted standard user must be denied"
        );
        assert!(
            assert_item_grant(&db.pool, item.id.clone(), true, &user.id)
                .await
                .is_ok(),
            "admin bypasses grants"
        );

        mariner_db::models::user_library::grant(&db.handle, user.id.clone(), lib.id.clone())
            .await
            .expect("grant");
        assert!(
            assert_item_grant(&db.pool, item.id, false, &user.id)
                .await
                .is_ok(),
            "granted standard user must pass"
        );
    }

    #[tokio::test]
    async fn show_and_season_grant_resolve_the_owning_library() {
        let db = test_db().await;
        let lib = seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
        let show = seed_tv_show(&db.handle, &lib.id, "Show", None).await;
        let season = seed_tv_season(&db.handle, &show.id, 1).await;
        let user = seed_user(&db.handle, "viewer", false).await;

        assert!(
            assert_show_grant(&db.pool, show.id.clone(), false, &user.id)
                .await
                .is_err()
        );
        assert!(
            assert_season_grant(&db.pool, season.id.clone(), false, &user.id)
                .await
                .is_err()
        );

        mariner_db::models::user_library::grant(&db.handle, user.id.clone(), lib.id.clone())
            .await
            .expect("grant");
        assert!(
            assert_show_grant(&db.pool, show.id, false, &user.id)
                .await
                .is_ok()
        );
        assert!(
            assert_season_grant(&db.pool, season.id, false, &user.id)
                .await
                .is_ok()
        );
    }
}
