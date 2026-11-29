//! Item service — single-item detail and the delete path.
//!
//! One business capability: the media item. Reads return one item with its
//! full enrichment (effective metadata, genres, cast, crew, favorites) plus
//! the detail-only companions (trailers, companies) and the episode artwork /
//! show-context fallbacks that flat item lists need. Writes remove an item
//! from the library.
//!
//! The DB rows go through the WriteActor's `DeleteItem` command (RESTRICT rows
//! are deleted in FK order); server-owned caches (downloads, subtitles,
//! trickplay) are collected and removed by a DETACHED background task. Media
//! files on disk are never touched. The background cleanup never shapes the
//! public method signatures (`Result<, ServiceError>`) — it runs fire-and-forget
//! after the DB commit so a slow/unavailable filesystem can't block the delete
//! request.

use crate::parental::ContentRestriction;
use crate::services::{access, CacheCleaner, ServiceError};
use crate::{ItemId, SeasonId, ShowId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::{
    company, download, favorite, genre, media_item, metadata_override, person, trailer,
    tv_season::{self, TvSeason},
    tv_show::{self, TvShow},
    Genre, MediaItem,
};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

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
    /// Whether the viewing user has favorited this item. `None` viewers
    /// (guest share tokens, which have no account) always see `false`.
    pub favorited: bool,
}

impl EnrichedItem {
    /// Presentability: the item has usable metadata — a real provider
    /// match or a fallback row with a non-empty title. An override-only item
    /// is synthesized in `effective_metadata_batch`, so its title override
    /// counts too. User-action rails (continue-watching/up-next) use this so a
    /// fully-missing item never surfaces.
    pub fn metadata_presentable(&self) -> bool {
        self.metadata
            .as_ref()
            .is_some_and(|metadata| !metadata.title.trim().is_empty())
    }
}

/// Where an art-less episode's poster actually lives after the episode →
/// season → show walk. The home feed resolves this server-side so its item
/// lists are fully self-contained: a continue-watching/favorites card must
/// never open a follow-up season/show request to learn its own artwork. The
/// owner also names the artwork-cache scope (the season/show image route).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EpisodeArtSource {
    /// The episode's season row carries the poster.
    Season(SeasonId),
    /// The season is art-less too; the show row carries it.
    Show(ShowId),
}

/// A media-item read service plus the delete path.
#[derive(Clone)]
pub struct ItemService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    cache_cleaner: CacheCleaner,
}

impl ItemService {
    /// Create an item service backed by the given pool, using the standard
    /// cache directories until [`Self::with_cache_cleaner`] replaces them.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            cache_cleaner: CacheCleaner::default_dirs(),
        }
    }

    /// Attach the write actor. Called after construction in the binary crate.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Replace the cache dirs this service cleans. Configured once at startup;
    /// there is no pointer shared with another service to keep in sync.
    pub fn with_cache_cleaner(mut self, cleaner: CacheCleaner) -> Self {
        self.cache_cleaner = cleaner;
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// Get a single item with its full enrichment.
    ///
    /// When a `restriction` is present, an item whose content rating is
    /// unknown or exceeds the max is reported as not found (404) — the
    /// restricted user must not even learn the item exists.
    /// `viewer`/`is_admin` enforce the grants model the same way:
    /// an ungranted standard user gets 404, never the item.
    pub async fn get_item(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        is_admin: bool,
    ) -> Result<EnrichedItem, ServiceError> {
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some(viewer) = &viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &item.library_id).await? {
                return Err(ModelError::MediaItemNotFound(item_id.to_string()).into());
            }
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

    /// Trailers attached to one item — the item-detail endpoint's companion
    /// fetch (lists leave `ItemResponse.trailers` empty; per-item trailer
    /// queries on a listing would N+1).
    pub async fn trailers_for_item(
        &self,
        item_id: ItemId,
    ) -> Result<Vec<mariner_db::models::Trailer>, ServiceError> {
        Ok(trailer::find_by_item_id(&self.pool, item_id).await?)
    }

    /// Production companies attached to one item (movie studios, episode
    /// production companies).
    pub async fn companies_for_item(
        &self,
        item_id: ItemId,
    ) -> Result<Vec<mariner_db::models::Company>, ServiceError> {
        Ok(company::find_companies_for_item(&self.pool, item_id).await?)
    }

    /// Load and enrich media items by id, preserving the given id order.
    ///
    /// Used by the playback surface (continue-watching) where the ordering
    /// comes from another table (position recency) rather than a media_item
    /// column. Ids that no longer resolve to a row are skipped.
    pub async fn get_items_in_order(
        &self,
        item_ids: Vec<ItemId>,
        viewer: Option<UserId>,
    ) -> Result<Vec<EnrichedItem>, ServiceError> {
        enrich_items_in_order(&self.pool, item_ids, viewer).await
    }

    /// Resolve the poster for episodes that have no poster of their own by
    /// walking the season → show chain, so flat item lists (the home feed's
    /// continue-watching and favorites) can ship fully self-contained
    /// responses — a card must never trigger a follow-up season/show fetch
    /// just to learn what to display.
    ///
    /// Only episodes lacking their own poster appear in the result (keyed by
    /// item id); movies/music and episodes with their own poster are absent.
    /// Each value names the season/show row whose poster the client should
    /// display — the owner doubles as the artwork-cache scope for the image
    /// route. Episodes whose whole chain is art-less are absent too: nothing
    /// exists to resolve, and the caller still marks the payload as resolved
    /// so the client does not re-walk an exhausted chain.
    ///
    /// The chain is walked in two batched round-trips (all needed seasons,
    /// then shows only for the art-less seasons) — never a query per episode.
    pub async fn resolve_episode_poster_fallback<'a, I>(
        &self,
        items: I,
    ) -> Result<HashMap<ItemId, EpisodeArtSource>, ServiceError>
    where
        I: IntoIterator<Item = &'a EnrichedItem>,
    {
        let items: Vec<&EnrichedItem> = items.into_iter().collect();
        // Candidate seasons: episodes whose effective metadata carries no
        // poster. Deduplicated so each season is walked once.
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

        // Fold each art-less episode onto its resolved poster source.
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

    /// Resolve each episode's `(show_title, season_number)` — the anchor the
    /// home rails label an episode card with. Batched: one season lookup and
    /// one show lookup for the whole list. Non-episodes and dangling chains are
    /// absent from the map.
    pub async fn resolve_episode_show_context<'a, I>(
        &self,
        items: I,
    ) -> Result<HashMap<ItemId, (String, i64)>, ServiceError>
    where
        I: IntoIterator<Item = &'a EnrichedItem>,
    {
        let items: Vec<&EnrichedItem> = items.into_iter().collect();
        let mut season_ids: Vec<SeasonId> = Vec::new();
        let mut seen: HashSet<SeasonId> = HashSet::new();
        for item in &items {
            if let Some(season_id) = &item.item.season_id {
                if seen.insert(season_id.clone()) {
                    season_ids.push(season_id.clone());
                }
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
    /// The DB teardown is synchronous; the server-owned cache files (download
    /// files, the per-item subtitle dir, the per-item trickplay dir) are
    /// removed by a background task. `MediaItemNotFound` when the item does not
    /// exist. A later rescan re-imports the file.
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

    /// Validate that every item exists and collect its server-owned cache paths
    /// (download files + per-item subtitle/trickplay/image/remux dirs). Must be
    /// called before deletion — the download rows are read here. Both reads are
    /// batched (no per-item round trip).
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

/// Attach effective metadata, genres, cast, crew, and favorites to a page
/// of items in parallel batch round-trips (no N+1 per-item queries).
///
/// Shared with the listing services (browse, search, favorites, shows, music)
/// that hydrate the same item shape without owning the item capability.
///
/// `viewer` is the authenticated user whose `favorited` flags are stamped;
/// `None` (guest share tokens — no account) yields `favorited: false`.
pub(crate) async fn enrich_items(
    pool: &SqlitePool,
    items: Vec<MediaItem>,
    viewer: Option<UserId>,
) -> Result<Vec<EnrichedItem>, ServiceError> {
    let item_ids: Vec<ItemId> = items.iter().map(|i| i.id.clone()).collect();
    // Hydration runs on every listing surface. Calling four batch queries
    // concurrently would check out the entire read pool per page; run them
    // sequentially so listings share the pool fairly.
    let mut metadata_map = metadata_override::effective_metadata_batch(pool, &item_ids).await?;
    let mut genre_map = genre::find_genres_for_items_batch(pool, &item_ids).await?;
    let mut cast_map = person::find_cast_for_items_batch(pool, &item_ids).await?;
    let mut crew_map = person::find_crew_for_items_batch(pool, &item_ids).await?;

    // Favorites: one bounded IN query per page for the viewing user, so
    // every item-returning surface can stamp `favorited` without an N+1.
    let favorited: HashSet<ItemId> = match viewer {
        Some(viewer) => favorite::find_favorited_item_ids(pool, viewer, &item_ids).await?,
        None => HashSet::new(),
    };

    Ok(items
        .into_iter()
        .map(|item| EnrichedItem {
            metadata: metadata_map.remove(&item.id),
            genres: genre_map.remove(&item.id).unwrap_or_default(),
            cast: cast_map.remove(&item.id).unwrap_or_default(),
            crew: crew_map.remove(&item.id).unwrap_or_default(),
            favorited: favorited.contains(&item.id),
            item,
        })
        .collect())
}

/// Load and enrich items by id, preserving the given id order.
///
/// Shared by the item service (continue-watching joins) and the favorites
/// listing, which both receive their order from another table rather than a
/// `media_item` column. Ids that no longer resolve to a row are skipped.
pub(crate) async fn enrich_items_in_order(
    pool: &SqlitePool,
    item_ids: Vec<ItemId>,
    viewer: Option<UserId>,
) -> Result<Vec<EnrichedItem>, ServiceError> {
    let items = media_item::find_by_ids(pool, &item_ids).await?;
    let mut by_id: HashMap<ItemId, MediaItem> =
        items.into_iter().map(|i| (i.id.clone(), i)).collect();
    let ordered: Vec<MediaItem> = item_ids.iter().filter_map(|id| by_id.remove(id)).collect();
    enrich_items(pool, ordered, viewer).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{now_secs, seed_company, seed_media_item_company, test_db};
    use crate::LibraryType;

    /// The item capability still returns the same detail shape the browse
    /// service used to: the enriched row plus the detail-only companions.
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
