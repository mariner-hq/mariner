//! Browse service — item listing and enrichment (ADR-022).
//!
//! Encapsulates the paginated item queries plus the batch enrichment round-trip
//! (effective metadata, genres, cast, crew) that previously lived, duplicated,
//! in every item-returning HTTP handler.

use crate::domain::{GenreId, ItemId, LibraryId, PersonId};
use crate::models::genre;
use crate::models::library;
use crate::models::media_item;
use crate::models::metadata_override;
use crate::models::person;
use crate::models::{Genre, MediaItem};
use crate::services::ServiceError;
use sqlx::SqlitePool;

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
}

impl BrowseService {
    /// Create a browse service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// List items in a library, paginated and enriched.
    ///
    /// Returns `ModelError::LibraryNotFound` if the library does not exist —
    /// the caller maps that to 404 rather than an empty page.
    pub async fn list_library_items(
        &self,
        library_id: LibraryId,
        offset: i64,
        limit: i64,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        // Verify the library exists first (404 for a bad id, not an empty list).
        library::find_by_id(&self.pool, library_id).await?;
        let total = media_item::count_by_library_id(&self.pool, library_id).await?;
        let items = media_item::find_by_library_id_paginated(
            &self.pool,
            &media_item::FindPaginated {
                library_id,
                offset,
                limit,
            },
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
    pub async fn list_genre_items(
        &self,
        genre_id: GenreId,
        offset: i64,
        limit: i64,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        genre::find_by_id(&self.pool, genre_id).await?;
        let total = genre::count_items_by_genre(&self.pool, genre_id).await?;
        let items = media_item::find_by_genre_id_paginated(
            &self.pool,
            &media_item::FindByGenrePaginated {
                genre_id,
                offset,
                limit,
            },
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
    pub async fn list_person_items(
        &self,
        person_id: PersonId,
        offset: i64,
        limit: i64,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        person::find_by_id(&self.pool, person_id).await?;
        let total = person::count_items_by_person(&self.pool, person_id).await?;
        let items = media_item::find_by_person_id_paginated(
            &self.pool,
            &media_item::FindByPersonPaginated {
                person_id,
                offset,
                limit,
            },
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
    pub async fn get_item(&self, item_id: ItemId) -> Result<EnrichedItem, ServiceError> {
        let item = media_item::find_by_id(&self.pool, item_id).await?;
        let mut enriched = self.enrich_batch(vec![item]).await?;
        // The batch is guaranteed to have exactly one element.
        Ok(enriched.remove(0))
    }

    /// Attach effective metadata, genres, cast, and crew to a page of items
    /// in parallel batch round-trips (no N+1 per-item queries).
    async fn enrich_batch(&self, items: Vec<MediaItem>) -> Result<Vec<EnrichedItem>, ServiceError> {
        enrich_items(&self.pool, items).await
    }
}

/// Shared enrichment helper used by other services (e.g. search) that need
/// the same batch round-trip without owning a browse capability.
pub(crate) async fn enrich_items(
    pool: &SqlitePool,
    items: Vec<MediaItem>,
) -> Result<Vec<EnrichedItem>, ServiceError> {
    let item_ids: Vec<ItemId> = items.iter().map(|i| i.id).collect();
    let (metadata_map, genre_map, cast_map, crew_map) = tokio::try_join!(
        metadata_override::effective_metadata_batch(pool, &item_ids),
        genre::find_genres_for_items_batch(pool, &item_ids),
        person::find_cast_for_items_batch(pool, &item_ids),
        person::find_crew_for_items_batch(pool, &item_ids),
    )?;

    Ok(items
        .into_iter()
        .map(|item| EnrichedItem {
            metadata: metadata_map.get(&item.id).cloned(),
            genres: genre_map.get(&item.id).cloned().unwrap_or_default(),
            cast: cast_map.get(&item.id).cloned().unwrap_or_default(),
            crew: crew_map.get(&item.id).cloned().unwrap_or_default(),
            item,
        })
        .collect())
}
