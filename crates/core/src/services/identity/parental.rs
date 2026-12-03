//! Parental-controls enforcement helpers — the shared single-item viewability
//! check used by every content-returning service.
//!
//! Listings push the filter into SQL; single-item surfaces resolve the stored
//! rating here so every entry point applies identical semantics.

use crate::parental::ContentRestriction;
use crate::{ItemId, SeasonId, ShowId};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_item;
use mariner_db::models::tv_season;
use mariner_db::models::tv_show;
use sqlx::SqlitePool;

/// A restricted show surfaces as `TvShowNotFound` (404), so a restricted user
/// cannot learn it exists; the caller's own lookup reports a missing show.
pub async fn assert_show_viewable(
    pool: &SqlitePool,
    restriction: Option<&ContentRestriction>,
    show_id: ShowId,
) -> Result<(), ModelError> {
    let Some(restriction) = restriction else {
        return Ok(());
    };
    let show = tv_show::find_by_id(pool, show_id.clone()).await?;
    if !restriction.allows(show.content_rating.as_deref()) {
        tracing::debug!(
            show_id = %show_id,
            max_rating = %restriction.max_rating,
            "show content rating exceeds the session restriction — reported as not found"
        );
        return Err(ModelError::TvShowNotFound(show_id.to_string()));
    }
    Ok(())
}

/// The season twin of [`assert_show_viewable`]; the caller still owns the
/// library-grant check.
pub async fn assert_season_viewable(
    pool: &SqlitePool,
    restriction: Option<&ContentRestriction>,
    season_id: SeasonId,
) -> Result<(), ModelError> {
    let Some(restriction) = restriction else {
        return Ok(());
    };
    let season = tv_season::find_by_id(pool, season_id.clone()).await?;
    assert_show_viewable(pool, Some(restriction), season.show_id).await
}

/// Checks both ratings that can apply: the item's own and, for an episode, its
/// show's (series are rated at the show level). A NULL or absent rating passes,
/// and `None` restriction short-circuits without a query.
pub async fn item_is_viewable(
    pool: &SqlitePool,
    restriction: Option<&ContentRestriction>,
    item_id: ItemId,
) -> Result<bool, ModelError> {
    let Some(restriction) = restriction else {
        return Ok(true);
    };
    let Some(ratings) = media_item::find_restriction_ratings(pool, item_id).await? else {
        return Ok(true);
    };
    Ok(restriction.allows(ratings.item_rating.as_deref())
        && restriction.allows(ratings.show_rating.as_deref()))
}

/// A restricted item surfaces as `MediaItemNotFound` (404), so a restricted user
/// cannot learn it exists. Unrestricted requests always pass.
pub async fn assert_item_viewable(
    pool: &SqlitePool,
    restriction: Option<&ContentRestriction>,
    item_id: ItemId,
) -> Result<(), ModelError> {
    if !item_is_viewable(pool, restriction, item_id.clone()).await? {
        // A restricted item and a missing one both surface as 404 by design; the
        // debug log is how an operator tells them apart.
        tracing::debug!(
            item_id = %item_id,
            max_rating = %restriction.map(|r| r.max_rating.as_str()).unwrap_or("<none>"),
            "content rating exceeds the session restriction — reported as not found"
        );
        return Err(ModelError::MediaItemNotFound(item_id.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use mariner_db::models::library::LibraryType;
    use mariner_db::models::media_metadata::NewMediaMetadata;

    async fn seed_item_with_rating(
        handle: &mariner_db::write_actor::WriteActorHandle,
        _pool: &sqlx::SqlitePool,
        path: &str,
        rating: Option<&str>,
    ) -> ItemId {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEED_COUNTER: AtomicU64 = AtomicU64::new(0);
        let t = test_support::now_secs();
        let lib = test_support::seed_library(
            handle,
            &format!(
                "parental_svc_{}_{}",
                t,
                SEED_COUNTER.fetch_add(1, Ordering::SeqCst)
            ),
            LibraryType::Movie,
            "",
        )
        .await;
        let item = test_support::seed_media_item_with(
            handle,
            &lib.id,
            path,
            test_support::SeedMediaItemOptions {
                size: 1024,
                ..Default::default()
            },
        )
        .await;
        test_support::insert_media_metadata(
            handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title(path.to_owned())
                .content_rating(rating.map(str::to_owned))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("insert metadata");
        item.id
    }

    #[tokio::test]
    async fn unrestricted_requests_short_circuit_without_a_query() {
        let pool = test_support::test_pool().await;
        // A nonexistent id still passes unrestricted; the caller's lookup reports 404.
        assert!(
            item_is_viewable(&pool, None, ItemId::new())
                .await
                .expect("no restriction")
        );
    }

    #[tokio::test]
    async fn item_is_viewable_applies_allow_list_semantics() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let allowed = seed_item_with_rating(&db.handle, &pool, "/movies/kid.mkv", Some("G")).await;
        let restricted =
            seed_item_with_rating(&db.handle, &pool, "/movies/scary.mkv", Some("R")).await;
        let unrated = seed_item_with_rating(&db.handle, &pool, "/movies/unrated.mkv", None).await;

        let restriction = ContentRestriction::from_max_rating("PG-13");
        assert!(
            item_is_viewable(&pool, Some(&restriction), allowed)
                .await
                .expect("query")
        );
        assert!(
            !item_is_viewable(&pool, Some(&restriction), restricted)
                .await
                .expect("query")
        );
        assert!(
            item_is_viewable(&pool, Some(&restriction), unrated)
                .await
                .expect("query")
        );
    }

    #[tokio::test]
    async fn assert_item_viewable_returns_404_for_restricted_items() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let restricted =
            seed_item_with_rating(&db.handle, &pool, "/movies/scary.mkv", Some("R")).await;
        let restriction = ContentRestriction::from_max_rating("PG-13");

        let err = assert_item_viewable(&pool, Some(&restriction), restricted.clone())
            .await
            .expect_err("restricted");
        assert!(matches!(
            err,
            ModelError::MediaItemNotFound(id) if id == restricted.to_string()
        ));

        assert!(assert_item_viewable(&pool, None, restricted).await.is_ok());
    }

    #[tokio::test]
    async fn item_is_viewable_blocks_an_unrated_episode_of_a_restricted_show() {
        let db = test_support::test_db().await;
        let lib = test_support::seed_library(&db.handle, "ParentalTV", LibraryType::Tv, "").await;
        let show =
            test_support::seed_tv_show(&db.handle, &lib.id, "Adult Show", Some("TV-MA")).await;
        let season = test_support::seed_tv_season(&db.handle, &show.id, 1).await;
        let episode = test_support::seed_media_item_with(
            &db.handle,
            &lib.id,
            "/tv/adult-show/s01e01.mkv",
            test_support::SeedMediaItemOptions {
                season_id: Some(season.id.clone()),
                episode_number: Some(1),
                ..Default::default()
            },
        )
        .await;

        // The episode carries no rating (series are rated at the show level), so an
        // item-only check would let it through every surface.
        assert!(
            !item_is_viewable(
                &db.pool,
                Some(&ContentRestriction::from_max_rating("TV-14")),
                episode.id.clone()
            )
            .await
            .expect("query")
        );
        assert!(
            item_is_viewable(
                &db.pool,
                Some(&ContentRestriction::from_max_rating("TV-MA")),
                episode.id.clone()
            )
            .await
            .expect("query")
        );
        assert!(
            item_is_viewable(&db.pool, None, episode.id)
                .await
                .expect("query")
        );
    }
}
