//! Parental-controls enforcement helpers (MAR-034) — the shared single-item
//! viewability check used by every content-returning service.
//!
//! Listing surfaces enforce at the query layer (SQL pushdown via
//! `media_metadata::push_content_rating_filter`); single-item surfaces
//! (streaming, subtitles, technical info, playback state, enrichment, …)
//! resolve the item's stored rating and apply [`ContentRestriction::allows`]
//! here so every entry point applies identical semantics with one
//! implementation.
//!
//! Functions return [`ModelError`] (not [`ServiceError`]) so each caller
//! converts through its own error type's `From<ModelError>` impl.

use crate::domain::ItemId;
use crate::models::error::ModelError;
use crate::models::media_metadata;
use crate::parental::ContentRestriction;
use sqlx::SqlitePool;

/// Whether the item's stored content rating is viewable under `restriction`.
///
/// Items with no metadata row or no rating pass (nothing to enforce — the
/// caller's own item lookup reports a missing item as 404). `None` restriction
/// (unrestricted request) short-circuits without a query.
pub async fn item_is_viewable(
    pool: &SqlitePool,
    restriction: Option<&ContentRestriction>,
    item_id: ItemId,
) -> Result<bool, ModelError> {
    let Some(restriction) = restriction else {
        return Ok(true);
    };
    let rating = media_metadata::find_optional_by_media_item_id(pool, item_id)
        .await?
        .and_then(|meta| meta.content_rating);
    Ok(restriction.allows(rating.as_deref()))
}

/// Reject access to an item whose rating exceeds the restriction with
/// `ModelError::MediaItemNotFound` (404) — a restricted user must not even
/// learn the item exists. Unrestricted requests always pass.
pub async fn assert_item_viewable(
    pool: &SqlitePool,
    restriction: Option<&ContentRestriction>,
    item_id: ItemId,
) -> Result<(), ModelError> {
    if !item_is_viewable(pool, restriction, item_id.clone()).await? {
        // A restricted item and a genuinely missing one both surface as 404
        // (no existence leak by design). Debug-log the restriction so
        // operators can tell the two apart.
        tracing::debug!(
            item_id = %item_id,
            max_rating = %restriction.map(|r| r.max_rating.as_str()).unwrap_or("<none>"),
            "content rating exceeds the session restriction — reported as not found (MAR-034)"
        );
        return Err(ModelError::MediaItemNotFound(item_id.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::library::{self, LibraryType, NewLibrary};
    use crate::models::media_item::{self, NewMediaItem};
    use crate::models::media_metadata::{self, NewMediaMetadata};
    use crate::test_support;

    async fn seed_item_with_rating(
        pool: &sqlx::SqlitePool,
        path: &str,
        rating: Option<&str>,
    ) -> ItemId {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEED_COUNTER: AtomicU64 = AtomicU64::new(0);
        let t = test_support::now_secs();
        let lib = library::insert(
            pool,
            &NewLibrary {
                name: format!(
                    "parental_svc_{}_{}",
                    t,
                    SEED_COUNTER.fetch_add(1, Ordering::SeqCst)
                ),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");
        let item = media_item::insert(
            pool,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path(path.to_owned())
                .size(1024)
                .mtime(t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert item");
        media_metadata::insert(
            pool,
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
        // A nonexistent item id still passes when there is no restriction —
        // the caller's own item lookup reports the 404.
        assert!(item_is_viewable(&pool, None, ItemId::new())
            .await
            .expect("no restriction"));
    }

    #[tokio::test]
    async fn item_is_viewable_applies_allow_list_semantics() {
        let pool = test_support::test_pool().await;
        let allowed = seed_item_with_rating(&pool, "/movies/kid.mkv", Some("G")).await;
        let restricted = seed_item_with_rating(&pool, "/movies/scary.mkv", Some("R")).await;
        let unrated = seed_item_with_rating(&pool, "/movies/unrated.mkv", None).await;

        let restriction = ContentRestriction::from_max_rating("PG-13");
        assert!(item_is_viewable(&pool, Some(&restriction), allowed)
            .await
            .expect("query"));
        assert!(!item_is_viewable(&pool, Some(&restriction), restricted)
            .await
            .expect("query"));
        assert!(item_is_viewable(&pool, Some(&restriction), unrated)
            .await
            .expect("query"));
    }

    #[tokio::test]
    async fn assert_item_viewable_returns_404_for_restricted_items() {
        let pool = test_support::test_pool().await;
        let restricted = seed_item_with_rating(&pool, "/movies/scary.mkv", Some("R")).await;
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
}
