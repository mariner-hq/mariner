//! Item service — single-item detail and the delete path.
//!
//! Delete's DB teardown goes through the WriteActor; server-owned cache files are
//! removed by a detached task after the commit, and media files are never touched.

use crate::parental::ContentRestriction;
use crate::services::{CacheCleaner, ServiceError, access};
use crate::{ItemId, SeasonId, ShowId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::{
    Genre, MediaItem, company, download, favorite, genre, media_item, metadata_override, person,
    trailer,
    tv_season::{self, TvSeason},
    tv_show::{self, TvShow},
};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// A media item with all enrichment data attached, ready for DTO mapping.
#[derive(Debug, Clone)]
pub struct EnrichedItem {
    pub item: MediaItem,
    /// Effective metadata (provider values with manual overrides layered on top).
    pub metadata: Option<metadata_override::EffectiveMetadata>,
    /// Empty if none or not yet enriched.
    pub genres: Vec<Genre>,
    /// Ordered by billing order.
    pub cast: Vec<person::CastWithPerson>,
    /// Ordered by job.
    pub crew: Vec<person::CrewWithPerson>,
    /// `None` viewers (guest share tokens, which have no account) always see `false`.
    pub favorited: bool,
    /// Display-only localized person names keyed by person id.
    pub person_translations:
        HashMap<String, mariner_db::models::metadata_translation::TranslationMap>,
}

impl EnrichedItem {
    /// Presentable = a usable effective title (provider metadata, a filename
    /// fallback, or a title override), so user-action rails never surface an
    /// untitled item.
    pub fn has_presentable_title(&self) -> bool {
        has_presentable_title(self.metadata.as_ref())
    }
}

/// A listing/card-sized item: effective metadata and viewer state only. Cast,
/// crew, genres, trailers, companies and person translations stay on
/// [`EnrichedItem`] for detail reads.
#[derive(Debug, Clone)]
pub struct ItemSummary {
    pub item: MediaItem,
    /// Effective metadata (provider values with manual overrides layered on top).
    pub metadata: Option<metadata_override::EffectiveMetadata>,
    /// `None` viewers (guest share tokens, which have no account) always see `false`.
    pub favorited: bool,
}

impl ItemSummary {
    /// Presentable = a usable effective title (provider metadata, a filename
    /// fallback, or a title override), so user-action rails never surface an
    /// untitled item.
    pub fn has_presentable_title(&self) -> bool {
        has_presentable_title(self.metadata.as_ref())
    }
}

fn has_presentable_title(metadata: Option<&metadata_override::EffectiveMetadata>) -> bool {
    metadata.is_some_and(|metadata| !metadata.title.trim().is_empty())
}

/// Where an art-less episode's poster lives after the episode → season → show
/// walk; the owner also names the artwork-cache scope for the image route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EpisodeArtSource {
    Season(SeasonId),
    Show(ShowId),
}

#[derive(Clone)]
pub struct ItemService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    cache_cleaner: CacheCleaner,
}

impl ItemService {
    /// Uses the standard cache dirs until [`Self::with_cache_cleaner`] replaces them.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            cache_cleaner: CacheCleaner::default_dirs(),
        }
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Configured once at startup; no shared pointer to keep in sync.
    pub fn with_cache_cleaner(mut self, cleaner: CacheCleaner) -> Self {
        self.cache_cleaner = cleaner;
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// A restricted or ungranted item is reported not found (404): the caller
    /// must not even learn the item exists.
    pub async fn get_item(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        is_admin: bool,
    ) -> Result<EnrichedItem, ServiceError> {
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some(viewer) = &viewer
            && !access::can_access_library(&self.pool, is_admin, viewer, &item.library_id).await?
        {
            return Err(ModelError::MediaItemNotFound(item_id.to_string()).into());
        }
        let mut enriched = enrich_items(&self.pool, vec![item], viewer).await?;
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

    /// Detail-only companion; lists leave `trailers` empty to avoid an N+1.
    pub async fn trailers_for_item(
        &self,
        item_id: ItemId,
    ) -> Result<Vec<mariner_db::models::Trailer>, ServiceError> {
        Ok(trailer::find_by_item_id(&self.pool, item_id).await?)
    }

    /// Detail-only companion (movie studios, episode production companies).
    pub async fn companies_for_item(
        &self,
        item_id: ItemId,
    ) -> Result<Vec<mariner_db::models::Company>, ServiceError> {
        Ok(company::find_companies_for_item(&self.pool, item_id).await?)
    }

    /// Preserves the given id order — used where the ordering comes from another
    /// table (continue-watching recency) rather than a `media_item` column. Ids
    /// that no longer resolve to a row are skipped.
    pub async fn get_items_in_order(
        &self,
        item_ids: Vec<ItemId>,
        viewer: Option<UserId>,
    ) -> Result<Vec<ItemSummary>, ServiceError> {
        enrich_item_summaries_in_order(&self.pool, item_ids, viewer).await
    }

    /// Resolve an art-less episode's poster by walking season → show, so flat
    /// item lists ship self-contained cards. Only episodes whose chain resolves
    /// appear, keyed by item id to the row whose poster the client renders (that
    /// row also scopes the artwork cache).
    ///
    /// Two batched round-trips — all seasons, then only art-less seasons' shows.
    pub async fn resolve_episode_poster_fallback<'a, I>(
        &self,
        items: I,
    ) -> Result<HashMap<ItemId, EpisodeArtSource>, ServiceError>
    where
        I: IntoIterator<Item = &'a ItemSummary>,
    {
        let items: Vec<&ItemSummary> = items.into_iter().collect();
        // Episodes with no poster of their own, deduplicated so each season is
        // walked once.
        let mut season_ids: Vec<SeasonId> = Vec::new();
        let mut seen: HashSet<SeasonId> = HashSet::new();
        for item in &items {
            let Some(season_id) = &item.item.season_id else {
                continue;
            };
            let has_own_poster = item
                .metadata
                .as_ref()
                .and_then(|m| m.poster_url.as_ref())
                .is_some();
            if !has_own_poster && seen.insert(season_id.clone()) {
                season_ids.push(season_id.clone());
            }
        }
        if season_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let seasons = tv_season::find_by_ids(&self.pool, &season_ids).await?;
        let season_by_id: HashMap<SeasonId, TvSeason> = seasons
            .into_iter()
            .map(|season| (season.id.clone(), season))
            .collect();

        // Shows are only needed for the seasons that carry no poster either.
        let mut show_ids: Vec<ShowId> = Vec::new();
        let mut seen_shows: HashSet<ShowId> = HashSet::new();
        for season in season_by_id.values() {
            if season.poster_url.is_none() && seen_shows.insert(season.show_id.clone()) {
                show_ids.push(season.show_id.clone());
            }
        }
        let show_by_id: HashMap<ShowId, TvShow> = tv_show::find_by_ids(&self.pool, &show_ids)
            .await?
            .into_iter()
            .map(|show| (show.id.clone(), show))
            .collect();

        let mut resolved: HashMap<ItemId, EpisodeArtSource> = HashMap::new();
        for item in items {
            let Some(season_id) = &item.item.season_id else {
                continue;
            };
            let has_own_poster = item
                .metadata
                .as_ref()
                .and_then(|m| m.poster_url.as_ref())
                .is_some();
            if has_own_poster {
                continue;
            }
            let Some(season) = season_by_id.get(season_id) else {
                continue; // season row gone — nothing to resolve to
            };
            let source = if season.poster_url.is_some() {
                EpisodeArtSource::Season(season.id.clone())
            } else if show_by_id
                .get(&season.show_id)
                .and_then(|show| show.poster_url.as_ref())
                .is_some()
            {
                EpisodeArtSource::Show(season.show_id.clone())
            } else {
                continue; // the whole chain is art-less
            };
            resolved.insert(item.item.id.clone(), source);
        }
        Ok(resolved)
    }

    /// Resolve each episode's `(show_title, season_number)` anchor for the home
    /// rails; one season and one show lookup for the whole list, never per item.
    pub async fn resolve_episode_show_context<'a, I>(
        &self,
        items: I,
    ) -> Result<HashMap<ItemId, (String, i64)>, ServiceError>
    where
        I: IntoIterator<Item = &'a ItemSummary>,
    {
        let items: Vec<&ItemSummary> = items.into_iter().collect();
        let mut season_ids: Vec<SeasonId> = Vec::new();
        let mut seen: HashSet<SeasonId> = HashSet::new();
        for item in &items {
            if let Some(season_id) = &item.item.season_id
                && seen.insert(season_id.clone())
            {
                season_ids.push(season_id.clone());
            }
        }
        if season_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let season_by_id: HashMap<SeasonId, TvSeason> =
            tv_season::find_by_ids(&self.pool, &season_ids)
                .await?
                .into_iter()
                .map(|season| (season.id.clone(), season))
                .collect();
        let mut show_ids: Vec<ShowId> = Vec::new();
        let mut seen_shows: HashSet<ShowId> = HashSet::new();
        for season in season_by_id.values() {
            if seen_shows.insert(season.show_id.clone()) {
                show_ids.push(season.show_id.clone());
            }
        }
        let show_by_id: HashMap<ShowId, TvShow> = tv_show::find_by_ids(&self.pool, &show_ids)
            .await?
            .into_iter()
            .map(|show| (show.id.clone(), show))
            .collect();

        let mut resolved: HashMap<ItemId, (String, i64)> = HashMap::new();
        for item in items {
            let Some(season_id) = &item.item.season_id else {
                continue;
            };
            let Some(season) = season_by_id.get(season_id) else {
                continue;
            };
            let Some(show) = show_by_id.get(&season.show_id) else {
                continue;
            };
            resolved.insert(
                item.item.id.clone(),
                (show.title.clone(), season.season_number),
            );
        }
        Ok(resolved)
    }

    /// Delete a media item and everything that references it.
    ///
    /// DB teardown is synchronous; server-owned cache files are removed by a
    /// detached background task and the media file on disk is never touched.
    /// `MediaItemNotFound` when the item does not exist; a later rescan re-imports it.
    pub async fn delete(&self, item_id: ItemId) -> Result<(), ServiceError> {
        let cache_paths = self
            .collect_cache_paths(std::slice::from_ref(&item_id))
            .await?;

        self.wa()?
            .delete_item(item_id)
            .await
            .map_err(|e| ServiceError::Repository(ModelError::DatabaseError(e.to_string())))?;

        self.cleanup_caches(cache_paths);
        Ok(())
    }

    /// Validate every item exists and collect its server-owned cache paths. Must
    /// run before deletion — the download rows are read here — and both reads are
    /// batched, never per item.
    pub async fn collect_cache_paths(
        &self,
        item_ids: &[ItemId],
    ) -> Result<Vec<PathBuf>, ServiceError> {
        if item_ids.is_empty() {
            return Ok(Vec::new());
        }

        let items = media_item::find_by_ids(&self.pool, item_ids).await?;
        let found: HashSet<ItemId> = items.into_iter().map(|item| item.id).collect();
        for item_id in item_ids {
            if !found.contains(item_id) {
                // Produce the canonical `MediaItemNotFound` error for the caller.
                media_item::find_by_id(&self.pool, item_id.clone()).await?;
            }
        }

        let downloads = download::find_by_item_ids(&self.pool, item_ids).await?;
        let mut by_item: HashMap<ItemId, Vec<mariner_db::models::Download>> = HashMap::new();
        for download in downloads {
            by_item
                .entry(download.media_item_id.clone())
                .or_default()
                .push(download);
        }

        let mut cache_paths = Vec::new();
        for item_id in item_ids {
            let downloads = by_item.remove(item_id).unwrap_or_default();
            cache_paths.extend(self.cache_cleaner.item_paths(item_id, &downloads));
        }
        Ok(cache_paths)
    }

    /// Spawn the detached cache cleanup collected by [`Self::collect_cache_paths`].
    pub fn cleanup_caches(&self, cache_paths: Vec<PathBuf>) {
        self.cache_cleaner.spawn_cleanup(cache_paths);
    }
}

/// Attach metadata and favorites in batch round-trips for listing summaries;
/// credits, genres, and person translations are detail-only. `viewer` `None`
/// (guest share tokens — no account) yields `favorited: false`.
pub(crate) async fn enrich_item_summaries(
    pool: &SqlitePool,
    items: Vec<MediaItem>,
    viewer: Option<UserId>,
) -> Result<Vec<ItemSummary>, ServiceError> {
    let item_ids: Vec<ItemId> = items.iter().map(|i| i.id.clone()).collect();
    let mut metadata_map = metadata_override::effective_metadata_batch(pool, &item_ids).await?;
    let favorited: HashSet<ItemId> = match viewer {
        Some(viewer) => favorite::find_favorited_item_ids(pool, viewer, &item_ids).await?,
        None => HashSet::new(),
    };

    Ok(items
        .into_iter()
        .map(|item| ItemSummary {
            metadata: metadata_map.remove(&item.id),
            favorited: favorited.contains(&item.id),
            item,
        })
        .collect())
}

/// Load and enrich listing summaries by id, preserving the given id order.
/// Missing ids are skipped.
pub(crate) async fn enrich_item_summaries_in_order(
    pool: &SqlitePool,
    item_ids: Vec<ItemId>,
    viewer: Option<UserId>,
) -> Result<Vec<ItemSummary>, ServiceError> {
    let items = media_item::find_by_ids(pool, &item_ids).await?;
    let mut by_id: HashMap<ItemId, MediaItem> =
        items.into_iter().map(|i| (i.id.clone(), i)).collect();
    let ordered: Vec<MediaItem> = item_ids.iter().filter_map(|id| by_id.remove(id)).collect();
    enrich_item_summaries(pool, ordered, viewer).await
}

/// Attach metadata, genres, cast, crew, and favorites in batch round-trips (no
/// N+1) for single-item detail reads. Listings use [`enrich_item_summaries`]
/// instead. `viewer` `None` (guest share tokens — no account) yields
/// `favorited: false`.
pub(crate) async fn enrich_items(
    pool: &SqlitePool,
    items: Vec<MediaItem>,
    viewer: Option<UserId>,
) -> Result<Vec<EnrichedItem>, ServiceError> {
    let item_ids: Vec<ItemId> = items.iter().map(|i| i.id.clone()).collect();
    // Four concurrent batch queries would check out the whole read pool per page;
    // run them sequentially so listings share the pool fairly.
    let mut metadata_map = metadata_override::effective_metadata_batch(pool, &item_ids).await?;
    let mut genre_map = genre::find_genres_for_items_batch(pool, &item_ids).await?;
    let mut cast_map = person::find_cast_for_items_batch(pool, &item_ids).await?;
    let mut crew_map = person::find_crew_for_items_batch(pool, &item_ids).await?;

    // One bounded IN query per page for the viewing user, never an N+1.
    let favorited: HashSet<ItemId> = match viewer {
        Some(viewer) => favorite::find_favorited_item_ids(pool, viewer, &item_ids).await?,
        None => HashSet::new(),
    };
    let mut person_ids: Vec<String> = Vec::new();
    for rows in cast_map.values() {
        person_ids.extend(rows.iter().map(|c| c.person_id.to_string()));
    }
    for rows in crew_map.values() {
        person_ids.extend(rows.iter().map(|c| c.person_id.to_string()));
    }
    person_ids.sort();
    person_ids.dedup();
    let person_translations =
        mariner_db::models::person_translation::find_for_persons(pool, &person_ids).await?;

    Ok(items
        .into_iter()
        .map(|item| {
            let cast = cast_map.remove(&item.id).unwrap_or_default();
            let crew = crew_map.remove(&item.id).unwrap_or_default();
            // Each item owns only the translations for its own cast/crew; every
            // row in the page must get its own copy (taking the shared map once
            // would leave every later item with an empty map).
            let item_person_translations = cast
                .iter()
                .map(|c| c.person_id.to_string())
                .chain(crew.iter().map(|c| c.person_id.to_string()))
                .filter_map(|person_id| {
                    person_translations
                        .get(&person_id)
                        .map(|translations| (person_id, translations.clone()))
                })
                .collect();
            EnrichedItem {
                metadata: metadata_map.remove(&item.id),
                genres: genre_map.remove(&item.id).unwrap_or_default(),
                cast,
                crew,
                favorited: favorited.contains(&item.id),
                person_translations: item_person_translations,
                item,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LibraryType;
    use crate::test_support::{now_secs, seed_company, seed_media_item_company, test_db};

    /// The detail shape: the enriched row plus the detail-only companions.
    #[tokio::test]
    async fn detail_read_returns_enriched_item_with_companions() {
        let db = test_db().await;
        let lib =
            crate::test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item =
            crate::test_support::seed_media_item(&db.handle, &lib.id, "/movies/detail.mkv").await;
        crate::test_support::seed_media_metadata(&db.handle, &item.id, "Detail Movie").await;
        let user = crate::test_support::seed_user(&db.handle, "viewer", true).await;
        crate::test_support::seed_user_favorite(&db.handle, &db.pool, &user.id, &item.id).await;

        let company = seed_company(&db.handle, "Detail Studio").await;
        seed_media_item_company(&db.handle, &item.id, &company.id).await;
        let t = now_secs();
        db.handle
            .insert(
                crate::WritePriority::Low,
                crate::TableName::MediaItemTrailers,
                vec![
                    "id",
                    "media_item_id",
                    "provider",
                    "provider_key",
                    "created_at",
                    "updated_at",
                ],
                vec![
                    crate::SqlValue::text(crate::TrailerId::new().to_string()),
                    crate::SqlValue::text(item.id.to_string()),
                    crate::SqlValue::text("tmdb"),
                    crate::SqlValue::text("trailer-key"),
                    crate::SqlValue::integer(t),
                    crate::SqlValue::integer(t),
                ],
            )
            .await
            .expect("seed trailer");

        let service = ItemService::new(db.pool.clone());
        let enriched = service
            .get_item(item.id.clone(), None, Some(user.id.clone()), true)
            .await
            .expect("get_item");

        assert_eq!(
            enriched.metadata.as_ref().map(|m| m.title.as_str()),
            Some("Detail Movie")
        );
        assert!(enriched.favorited, "viewer favorite is stamped");
        assert_eq!(
            service
                .trailers_for_item(item.id.clone())
                .await
                .expect("trailers")
                .len(),
            1,
            "the item's trailer is attached to the detail read"
        );
        assert_eq!(
            service
                .companies_for_item(item.id.clone())
                .await
                .expect("companies")[0]
                .name,
            "Detail Studio"
        );

        // The batch loader keeps the caller's order and skips unknown ids.
        let ordered = service
            .get_items_in_order(
                vec![crate::ItemId::new(), item.id.clone()],
                Some(user.id.clone()),
            )
            .await
            .expect("get_items_in_order");
        assert_eq!(ordered.len(), 1);
        assert_eq!(ordered[0].item.id, item.id);
    }
}
