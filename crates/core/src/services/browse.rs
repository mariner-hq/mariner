//! Browse service — item listing and enrichment (ADR-022).
//!
//! Encapsulates the paginated item queries plus the batch enrichment round-trip
//! (effective metadata, genres, cast, crew) that previously lived, duplicated,
//! in every item-returning HTTP handler.

use crate::domain::{GenreId, ItemId, LibraryId, PersonId, UserId};
use crate::models::error::ModelError;
use crate::models::favorite;
use crate::models::genre;
use crate::models::library;
use crate::models::media_item;
use crate::models::metadata_override;
use crate::models::person;
use crate::models::technical_info::{
    self, MediaAudioTrack, MediaSubtitleTrack, MediaTechnicalInfo,
};
use crate::models::{Genre, MediaItem};
use crate::parental::ContentRestriction;
use crate::services::parental::assert_item_viewable;
use crate::services::playback::PlaybackService;
use crate::services::probe::{ProbeTask, ProbeWorkerPool};
use crate::services::ServiceError;
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::HashSet;

/// A media item with all enrichment data attached, ready for DTO mapping.
#[derive(Debug, Clone)]
pub struct EnrichedItem {
    /// The raw media item row.
    pub item: MediaItem,
    /// Effective metadata (provider values with manual overrides layered on top).
    pub metadata: Option<metadata_override::EffectiveMetadata>,
    /// Genres tagged on the item (empty if none or not yet enriched).
    pub genres: Vec<Genre>,
    /// Cast credited on the item, ordered by billing order.
    pub cast: Vec<person::CastWithPerson>,
    /// Crew credited on the item, ordered by job.
    pub crew: Vec<person::CrewWithPerson>,
    /// Whether the default owner has favorited this item (MAR-022). Under the
    /// single-owner model this is a boolean per item; MAR-033/034 replaces the
    /// owner lookup with the authenticated user.
    pub favorited: bool,
}

/// A paginated page of enriched items plus pagination metadata.
#[derive(Debug, Clone)]
pub struct PaginatedItemsResult {
    /// The items on this page, fully enriched.
    pub items: Vec<EnrichedItem>,
    /// Total number of matching items across all pages.
    pub total: i64,
    /// Number of items skipped.
    pub offset: i64,
    /// Maximum items on this page.
    pub limit: i64,
}

/// Item browsing capability: paginated listing by library/genre/person and
/// single-item detail, each with batch enrichment.
#[derive(Clone)]
pub struct BrowseService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl BrowseService {
    /// Create a browse service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    /// Attach the handle. Called from main.rs after AppState construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> &WriteActorHandle {
        self.write_actor
            .as_ref()
            .expect("write_actor not set — call with_write_actor() before any write")
    }

    /// List items in a library, paginated and enriched.
    ///
    /// Returns `ModelError::LibraryNotFound` if the library does not exist —
    /// the caller maps that to 404 rather than an empty page.
    /// `restriction` (MAR-034) excludes restricted items at the query layer.
    pub async fn list_library_items(
        &self,
        library_id: LibraryId,
        offset: i64,
        limit: i64,
        sort: media_item::LibraryItemSort,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        // Verify the library exists first (404 for a bad id, not an empty list).
        library::find_by_id(&self.pool, library_id.clone()).await?;
        let total =
            media_item::count_by_library_id(&self.pool, library_id.clone(), restriction).await?;
        let items = media_item::find_by_library_id_paginated(
            &self.pool,
            &media_item::FindPaginated {
                library_id,
                offset,
                limit,
                sort,
            },
            restriction,
        )
        .await?;
        let items = self.enrich_batch(items).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
        })
    }

    /// List items tagged with a genre, paginated and enriched.
    /// `restriction` (MAR-034) excludes restricted items at the query layer.
    pub async fn list_genre_items(
        &self,
        genre_id: GenreId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        genre::find_by_id(&self.pool, genre_id.clone()).await?;
        let total = genre::count_items_by_genre(&self.pool, genre_id.clone(), restriction).await?;
        let items = media_item::find_by_genre_id_paginated(
            &self.pool,
            &media_item::FindByGenrePaginated {
                genre_id,
                offset,
                limit,
            },
            restriction,
        )
        .await?;
        let items = self.enrich_batch(items).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
        })
    }

    /// List items a person is credited in (cast or crew), paginated and enriched.
    /// `restriction` (MAR-034) excludes restricted items at the query layer.
    pub async fn list_person_items(
        &self,
        person_id: PersonId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        person::find_by_id(&self.pool, person_id.clone()).await?;
        let total =
            person::count_items_by_person(&self.pool, person_id.clone(), restriction).await?;
        let items = media_item::find_by_person_id_paginated(
            &self.pool,
            &media_item::FindByPersonPaginated {
                person_id,
                offset,
                limit,
            },
            restriction,
        )
        .await?;
        let items = self.enrich_batch(items).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
        })
    }

    /// Get a single item with its full enrichment.
    ///
    /// When a `restriction` is present (MAR-034), an item whose content
    /// rating is unknown or exceeds the max is reported as not found (404) —
    /// the restricted user must not even learn the item exists.
    pub async fn get_item(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<EnrichedItem, ServiceError> {
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        let mut enriched = self.enrich_batch(vec![item]).await?;
        // The batch is guaranteed to have exactly one element.
        let enriched = enriched.remove(0);

        if let Some(restriction) = restriction {
            let rating = enriched
                .metadata
                .as_ref()
                .and_then(|m| m.content_rating.as_deref());
            if !restriction.allows(rating) {
                return Err(ModelError::MediaItemNotFound(item_id.to_string()).into());
            }
        }

        Ok(enriched)
    }

    /// Load and enrich media items by id, preserving the given id order.
    ///
    /// Used by the playback surface (continue-watching) where the ordering
    /// comes from another table (position recency) rather than a media_item
    /// column. Ids that no longer resolve to a row are skipped.
    pub async fn get_items_in_order(
        &self,
        item_ids: Vec<ItemId>,
    ) -> Result<Vec<EnrichedItem>, ServiceError> {
        let items = media_item::find_by_ids(&self.pool, &item_ids).await?;
        let mut by_id: std::collections::HashMap<ItemId, MediaItem> =
            items.into_iter().map(|i| (i.id.clone(), i)).collect();
        let ordered: Vec<MediaItem> = item_ids.iter().filter_map(|id| by_id.remove(id)).collect();
        enrich_items(&self.pool, self.wa(), ordered).await
    }

    /// Get an item's probed technical data (MAR-021): the summary row plus
    /// audio and subtitle tracks.
    ///
    /// Returns `None` when the item exists but has not been probed yet —
    /// absence is a normal state, not an error. A nonexistent item id yields
    /// `ModelError::MediaItemNotFound` (404). A `restriction` (MAR-034)
    /// reports restricted items as not found.
    pub async fn get_technical_info(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Option<TechnicalInfoDetail>, ServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        media_item::find_by_id(&self.pool, item_id.clone()).await?;

        let (summary, audio_tracks, subtitle_tracks) = tokio::try_join!(
            technical_info::find_optional_by_media_item_id(&self.pool, item_id.clone()),
            technical_info::find_audio_tracks_by_media_item_id(&self.pool, item_id.clone()),
            technical_info::find_subtitle_tracks_by_media_item_id(&self.pool, item_id),
        )?;

        Ok(summary.map(|summary| TechnicalInfoDetail {
            summary,
            audio_tracks,
            subtitle_tracks,
        }))
    }

    /// Technical info for an item, with lazy-probe enqueue when not yet probed.
    ///
    /// Behaves identically to [`get_technical_info`](Self::get_technical_info) but
    /// when the item has no stored probe data and a probe worker pool is
    /// available, looks up the item's path/mtime and enqueues a probe task
    /// for eventual ffprobe. Returns the same `None` response — the probe
    /// will populate data for the next request.
    pub async fn get_technical_info_or_request_probe(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        probe_pool: Option<&ProbeWorkerPool>,
    ) -> Result<Option<TechnicalInfoDetail>, ServiceError> {
        let detail = self
            .get_technical_info(item_id.clone(), restriction)
            .await?;
        if detail.is_none() {
            if let Some(probe) = probe_pool {
                if let Ok(item) = media_item::find_by_id(&self.pool, item_id).await {
                    probe.enqueue(vec![ProbeTask {
                        library_id: item.library_id,
                        item_id: item.id,
                        path: item.path,
                        mtime: item.mtime,
                        generation: 0,
                    }]);
                }
            }
        }
        Ok(detail)
    }

    /// Attach effective metadata, genres, cast, crew, and favorites to a page
    /// of items in parallel batch round-trips (no N+1 per-item queries).
    async fn enrich_batch(&self, items: Vec<MediaItem>) -> Result<Vec<EnrichedItem>, ServiceError> {
        enrich_items(&self.pool, self.wa(), items).await
    }
}

/// An item's probed technical data, ready for DTO mapping (MAR-021).
#[derive(Debug, Clone)]
pub struct TechnicalInfoDetail {
    /// The summary `media_technical_info` row.
    pub summary: MediaTechnicalInfo,
    /// Probed audio streams, ordered by track index.
    pub audio_tracks: Vec<MediaAudioTrack>,
    /// Probed subtitle streams, ordered by track index.
    pub subtitle_tracks: Vec<MediaSubtitleTrack>,
}

/// Resolve the single default owner's id (MAR-025).
///
/// Reuses [`PlaybackService::ensure_default_owner`] so the owner row is
/// created exactly once and every user-scoped capability shares the same
/// helper. MAR-033/034 replaces this with the authenticated user.
pub(crate) async fn default_owner_id(
    pool: &SqlitePool,
    wa: &WriteActorHandle,
) -> Result<UserId, ServiceError> {
    Ok(PlaybackService::new(pool.clone())
        .with_write_actor(wa.clone())
        .ensure_default_owner()
        .await?
        .id)
}

/// Shared enrichment helper used by other services (e.g. search) that need
/// the same batch round-trip without owning a browse capability.
pub(crate) async fn enrich_items(
    pool: &SqlitePool,
    wa: &WriteActorHandle,
    items: Vec<MediaItem>,
) -> Result<Vec<EnrichedItem>, ServiceError> {
    let item_ids: Vec<ItemId> = items.iter().map(|i| i.id.clone()).collect();
    let (metadata_map, genre_map, cast_map, crew_map) = tokio::try_join!(
        metadata_override::effective_metadata_batch(pool, &item_ids),
        genre::find_genres_for_items_batch(pool, &item_ids),
        person::find_cast_for_items_batch(pool, &item_ids),
        person::find_crew_for_items_batch(pool, &item_ids),
    )?;

    // Favorites (MAR-022): one bounded IN query per page for the default
    // owner, so every item-returning surface can stamp `favorited` without an
    // N+1. Under multi-user this becomes the authenticated user's id.
    let owner_id = default_owner_id(pool, wa).await?;
    let favorited: HashSet<ItemId> =
        favorite::find_favorited_item_ids(pool, owner_id, &item_ids).await?;

    Ok(items
        .into_iter()
        .map(|item| EnrichedItem {
            metadata: metadata_map.get(&item.id).cloned(),
            genres: genre_map.get(&item.id).cloned().unwrap_or_default(),
            cast: cast_map.get(&item.id).cloned().unwrap_or_default(),
            crew: crew_map.get(&item.id).cloned().unwrap_or_default(),
            favorited: favorited.contains(&item.id),
            item,
        })
        .collect())
}
