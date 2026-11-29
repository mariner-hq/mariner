//! Browse service — item listing and enrichment.
//!
//! Encapsulates the paginated item queries plus the batch enrichment round-trip
//! (effective metadata, genres, cast, crew) that previously lived, duplicated,
//! in every item-returning HTTP handler.

use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::mount_health::MountHealth;
use crate::services::parental::assert_item_viewable;
use crate::services::probe::{ProbeTask, ProbeWorkerPool};
use crate::services::viewer::Viewer;
use crate::services::ServiceError;
use crate::{GenreId, ItemId, LibraryId, PersonId, SeasonId, ShowId, UserId};
use mariner_db::models::browse_query::{
    self, BrowseParams, BrowseQuery, BrowseScope, FilterNode, SortKey,
};
use mariner_db::models::error::ModelError;
use mariner_db::models::favorite;
use mariner_db::models::genre;
use mariner_db::models::library;
use mariner_db::models::media_item;
use mariner_db::models::metadata_override;
use mariner_db::models::person;
use mariner_db::models::subtitle::{self, Subtitle};
use mariner_db::models::technical_info::{self, MediaAudioTrack, MediaTechnicalInfo};
use mariner_db::models::tv_season::{self, TvSeason};
use mariner_db::models::tv_show::{self, TvShow};
use mariner_db::models::{Genre, MediaItem, SearchMatch};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};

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

/// One browsable library entry. A library is never a flat pile of media
/// items: a TV entry carries its full show → seasons → episodes subtree, so a
/// TV show's episodes never spill into a movie/music listing.
#[derive(Debug, Clone)]
pub enum LibraryItem {
    /// A movie file (movie-type libraries / non-TV genre hits).
    Movie(EnrichedItem),
    /// A music track bound to an album (album_id set).
    Music(EnrichedItem),
    /// A TV show with its seasons, each season carrying its episodes.
    Tv(TvShowEntry),
}

/// A TV show entry with its seasons — the `LibraryItem::Tv` payload.
#[derive(Debug, Clone)]
pub struct TvShowEntry {
    pub show: TvShow,
    pub seasons: Vec<TvSeasonEntry>,
}

/// A single season within a show entry, with its episodes.
#[derive(Debug, Clone)]
pub struct TvSeasonEntry {
    pub season: TvSeason,
    pub episodes: Vec<EnrichedItem>,
}

/// A paginated page of [`LibraryItem`] entries plus pagination metadata.
#[derive(Debug, Clone)]
pub struct PaginatedLibraryResult {
    /// The entries on this page, in title order across kinds.
    pub items: Vec<LibraryItem>,
    /// Total number of matching entries across all pages.
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
}

/// Item browsing capability: paginated listing by library/genre/person and
/// single-item detail, each with batch enrichment.
#[derive(Clone)]
pub struct BrowseService {
    pool: SqlitePool,
    /// Optional per-library mount circuit breaker. `None` in unit tests and
    /// compatibility shims; the binary attaches the shared registry so a
    /// library listing against a dead mount fails with 503 instead of serving
    /// an empty page (or parking another blocking-pool thread).
    mount_health: Option<MountHealth>,
}

impl BrowseService {
    /// Create a browse service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            mount_health: None,
        }
    }

    /// Attach the shared mount-health registry. Called from the binary's
    /// wiring (and by `AppState::with_mount_health`).
    pub fn with_mount_health(mut self, mount_health: MountHealth) -> Self {
        self.mount_health = Some(mount_health);
        self
    }

    /// List a library's content as structured [`LibraryItem`] entries,
    /// paginated and enriched.
    ///
    /// A scope adapter over [`Self::query_entries`]: the library listing and
    /// `POST /browse {scope: library}` are one predicate, so the grid, its
    /// total, and the gating can never drift. A TV library yields
    /// `LibraryItem::Tv` entries (with their season → episode subtree); every
    /// other type yields flat items, because the engine's item branch excludes
    /// episodes.
    ///
    /// An unknown or ungranted library is a 404 — the engine's `allowed`
    /// conjunct would otherwise report an empty page for a library the viewer
    /// may not know exists.
    pub async fn list_library_entries(
        &self,
        library_id: LibraryId,
        offset: i64,
        limit: i64,
        sorts: Vec<SortKey>,
        viewer: &Viewer,
    ) -> Result<PaginatedLibraryResult, ServiceError> {
        self.list_library_entries_filtered(library_id, None, offset, limit, sorts, viewer)
            .await
    }

    /// Query one library without re-resolving its existence/grant.
    ///
    /// The caller must already have validated the library (for example, it
    /// came from `LibraryService::list_all`, which applies the viewer's
    /// grants). The engine still applies the viewer's visibility/rating
    /// predicate; this only removes the redundant `find_by_id` +
    /// `can_access_library` round-trips on fan-out paths such as home.
    pub(crate) async fn query_entries_for_library(
        &self,
        library_id: LibraryId,
        offset: i64,
        limit: i64,
        sorts: Vec<SortKey>,
        viewer: &Viewer,
    ) -> Result<PaginatedLibraryResult, ServiceError> {
        self.query_entries(
            &BrowseQuery {
                scope: BrowseScope::Library(library_id),
                filter: None,
                sorts,
                offset,
                limit,
            },
            viewer,
        )
        .await
    }

    /// [`Self::list_library_entries`] with an optional compound filter (the
    /// guest library search builds a title `Contains` clause). Same library
    /// existence + grant checks, same engine.
    pub async fn list_library_entries_filtered(
        &self,
        library_id: LibraryId,
        filter: Option<FilterNode>,
        offset: i64,
        limit: i64,
        sorts: Vec<SortKey>,
        viewer: &Viewer,
    ) -> Result<PaginatedLibraryResult, ServiceError> {
        library::find_by_id(&self.pool, library_id.clone()).await?;
        if let Some(user_id) = &viewer.user_id {
            if !access::can_access_library(&self.pool, viewer.is_admin, user_id, &library_id)
                .await?
            {
                return Err(ModelError::LibraryNotFound(library_id.to_string()).into());
            }
        }
        // Fail fast on a library whose mount the circuit breaker has opened.
        // The DB row exists, but listing it would silently serve an empty
        // page (or, worse, drive a filesystem read against a dead mount).
        // The circuit is opened by the scan-start probe / retry tick; browse
        // only reads the cached verdict and never probes.
        if let Some(mount_health) = &self.mount_health {
            mount_health.ensure_available(&library_id)?;
        }
        self.query_entries(
            &BrowseQuery {
                scope: BrowseScope::Library(library_id),
                filter,
                sorts,
                offset,
                limit,
            },
            viewer,
        )
        .await
    }

    /// List items tagged with a genre, paginated and enriched.
    ///
    /// A thin scope adapter over [`Self::query_entries`]: the genre listing and
    /// `POST /browse {scope: genre}` are the same predicate, so a genre's grid
    /// and the same query sent through the compound engine can never disagree
    ///  A missing genre is still a 404 — the scope predicate would
    /// only report an empty page.
    pub async fn list_genre_items(
        &self,
        genre_id: GenreId,
        offset: i64,
        limit: i64,
        viewer: &Viewer,
    ) -> Result<PaginatedLibraryResult, ServiceError> {
        genre::find_by_id(&self.pool, genre_id.clone()).await?;
        self.query_entries(
            &BrowseQuery::new(BrowseScope::Genre(genre_id), offset, limit),
            viewer,
        )
        .await
    }

    /// List items a person is credited in (cast or crew), paginated and
    /// enriched. TV hits surface as their full show entry.
    ///
    /// The person-credits scope adapter over [`Self::query_entries`], exactly
    /// like [`Self::list_genre_items`]. A missing person is still a 404.
    pub async fn list_person_items(
        &self,
        person_id: PersonId,
        offset: i64,
        limit: i64,
        viewer: &Viewer,
    ) -> Result<PaginatedLibraryResult, ServiceError> {
        person::find_by_id(&self.pool, person_id.clone()).await?;
        self.query_entries(
            &BrowseQuery::new(BrowseScope::Person(person_id), offset, limit),
            viewer,
        )
        .await
    }

    /// Run a compound [`BrowseQuery`] against the items ∪ shows union — the
    /// unified listing behind library, genre, person, and collection browse.
    ///
    /// The page and its total come from one predicate, so they cannot drift.
    /// `scope` selects the universe; `Favorites` is rejected here because
    /// favorites are file-level and use [`Self::query_favorites`].
    pub async fn query_entries(
        &self,
        query: &BrowseQuery,
        viewer: &Viewer,
    ) -> Result<PaginatedLibraryResult, ServiceError> {
        if query.scope == BrowseScope::Favorites {
            return Err(ModelError::InvalidModel(
                "favorites use the flat favorites query, not the entries query",
            )
            .into());
        }
        let params = BrowseParams::new(
            query,
            viewer.restriction(),
            viewer.allowed_libraries(),
            viewer.user_id.as_ref(),
            crate::util::now_secs()?,
        );
        let (matches, total) = tokio::try_join!(
            browse_query::browse_matches(&self.pool, &params),
            browse_query::count_browse_matches(&self.pool, &params),
        )?;
        let items = hydrate_union_entries(&self.pool, matches, viewer.user_id.clone()).await?;
        Ok(PaginatedLibraryResult {
            items,
            total,
            offset: query.offset,
            limit: query.limit,
        })
    }

    /// The viewer-scoped total for a query — the same predicate
    /// [`Self::query_entries`] pages over, so a card's count can never disagree
    /// with the list it heads.
    pub async fn count_entries(
        &self,
        query: &BrowseQuery,
        viewer: &Viewer,
    ) -> Result<i64, ServiceError> {
        let params = BrowseParams::new(
            query,
            viewer.restriction(),
            viewer.allowed_libraries(),
            viewer.user_id.as_ref(),
            crate::util::now_secs()?,
        );
        Ok(browse_query::count_browse_matches(&self.pool, &params).await?)
    }

    /// Run a compound [`BrowseQuery`] against the viewer's favorited media
    /// items — the flat, file-level counterpart of [`Self::query_entries`]
    ///
    pub async fn query_favorites(
        &self,
        query: &BrowseQuery,
        viewer: &Viewer,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        let user_id = viewer.user_id.clone().ok_or(ModelError::InvalidModel(
            "favorites require an authenticated viewer",
        ))?;
        let params = BrowseParams::new(
            query,
            viewer.restriction(),
            viewer.allowed_libraries(),
            viewer.user_id.as_ref(),
            crate::util::now_secs()?,
        );
        let (matches, total) = tokio::try_join!(
            browse_query::browse_favorite_matches(&self.pool, &params, &user_id),
            browse_query::count_favorite_matches(&self.pool, &params, &user_id),
        )?;
        let ids = matches
            .iter()
            .map(|m| match m {
                // The favorites path reads media_items only, so every match is
                // an item; a show would mean the compiler drifted from the flat
                // favorites predicate.
                SearchMatch::Item(id) => Ok(id.clone()),
                SearchMatch::Show(id) => Err(ModelError::DatabaseError(format!(
                    "favorites query returned a show match: {id}"
                ))),
            })
            .collect::<Result<Vec<ItemId>, ModelError>>()?;
        let items = self.get_items_in_order(ids, viewer.user_id.clone()).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset: query.offset,
            limit: query.limit,
        })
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
        let mut enriched = self.enrich_batch(vec![item], viewer).await?;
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
        Ok(mariner_db::models::trailer::find_by_item_id(&self.pool, item_id).await?)
    }

    /// Production companies attached to one item (movie studios, episode
    /// production companies).
    pub async fn companies_for_item(
        &self,
        item_id: ItemId,
    ) -> Result<Vec<mariner_db::models::Company>, ServiceError> {
        Ok(mariner_db::models::company::find_companies_for_item(&self.pool, item_id).await?)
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
        let items = media_item::find_by_ids(&self.pool, &item_ids).await?;
        let mut by_id: std::collections::HashMap<ItemId, MediaItem> =
            items.into_iter().map(|i| (i.id.clone(), i)).collect();
        let ordered: Vec<MediaItem> = item_ids.iter().filter_map(|id| by_id.remove(id)).collect();
        enrich_items(&self.pool, ordered, viewer).await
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

    /// Get an item's probed technical data: the summary row plus audio and
    /// subtitle tracks.
    ///
    /// Returns `None` when the item exists but has not been probed yet —
    /// absence is a normal state, not an error. A nonexistent item id yields
    /// `ModelError::MediaItemNotFound` (404). A `restriction` reports
    /// restricted items as not found.
    pub async fn get_technical_info(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        is_admin: bool,
    ) -> Result<Option<TechnicalInfoDetail>, ServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some(viewer) = &viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &item.library_id).await? {
                return Err(ModelError::MediaItemNotFound(item_id.to_string()).into());
            }
        }

        // Sequential to stay inside the two-connection read budget: this is a
        // single-item detail path, so three concurrent queries would starve
        // other requests for no meaningful latency win.
        let summary =
            technical_info::find_optional_by_media_item_id(&self.pool, item_id.clone()).await?;
        let audio_tracks =
            technical_info::find_audio_tracks_by_media_item_id(&self.pool, item_id.clone()).await?;
        let subtitle_tracks = subtitle::find_embedded_by_media_item_id(&self.pool, item_id).await?;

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
        viewer: Option<UserId>,
        is_admin: bool,
        probe_pool: Option<&ProbeWorkerPool>,
    ) -> Result<Option<TechnicalInfoDetail>, ServiceError> {
        let detail = self
            .get_technical_info(item_id.clone(), restriction, viewer, is_admin)
            .await?;
        if detail.is_none() {
            if let Some(probe) = probe_pool {
                if let Ok(item) = media_item::find_by_id(&self.pool, item_id).await {
                    probe
                        .enqueue(vec![ProbeTask {
                            library_id: item.library_id,
                            item_id: item.id,
                            path: item.path,
                            mtime: item.mtime,
                            generation: 0,
                        }])
                        .await;
                }
            }
        }
        Ok(detail)
    }

    /// Attach effective metadata, genres, cast, crew, and favorites to a page
    /// of items in parallel batch round-trips (no N+1 per-item queries).
    async fn enrich_batch(
        &self,
        items: Vec<MediaItem>,
        viewer: Option<UserId>,
    ) -> Result<Vec<EnrichedItem>, ServiceError> {
        enrich_items(&self.pool, items, viewer).await
    }
}

/// An item's probed technical data, ready for DTO mapping.
#[derive(Debug, Clone)]
pub struct TechnicalInfoDetail {
    /// The summary `media_technical_info` row.
    pub summary: MediaTechnicalInfo,
    /// Probed audio streams, ordered by track index.
    pub audio_tracks: Vec<MediaAudioTrack>,
    /// Probed subtitle streams (unified `subtitles` rows, source `embedded`),
    /// ordered by track index.
    pub subtitle_tracks: Vec<Subtitle>,
}

/// Shared enrichment helper used by other services (e.g. search) that need
/// the same batch round-trip without owning a browse capability.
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

/// Hydrate a page of union matches (items + shows) into an ordered list of
/// structured [`LibraryItem`] entries, preserving the union's title order.
///
/// Shared by the search service and the browse listings that reuse the same
/// union shape (genre items, person credits). Item matches become
/// `LibraryItem::Movie`/`Music`; show matches become `LibraryItem::Tv` with
/// their full season → episode subtree batch-attached. No flattened watchlist
/// is produced — a show's episodes travel inside the show entry.
///
/// `viewer` is the authenticated user whose `favorited` flags are stamped;
/// `None` (guest share tokens — no account) yields `favorited: false`.
pub(crate) async fn hydrate_union_entries(
    pool: &SqlitePool,
    matches: Vec<media_item::SearchMatch>,
    viewer: Option<UserId>,
) -> Result<Vec<LibraryItem>, ServiceError> {
    let mut item_ids: Vec<ItemId> = Vec::new();
    let mut show_ids: Vec<ShowId> = Vec::new();
    for m in &matches {
        match m {
            SearchMatch::Item(id) => item_ids.push(id.clone()),
            SearchMatch::Show(id) => show_ids.push(id.clone()),
        }
    }

    let (items, show_entries) = tokio::try_join!(
        async {
            let raw = media_item::find_by_ids(pool, &item_ids).await?;
            enrich_items(pool, raw, viewer.clone()).await
        },
        hydrate_shows_shim(pool, &show_ids, viewer.clone()),
    )?;

    let mut item_map: HashMap<ItemId, EnrichedItem> = items
        .into_iter()
        .map(|item| (item.item.id.clone(), item))
        .collect();
    let mut show_map: HashMap<ShowId, TvShowEntry> = show_entries
        .into_iter()
        .map(|entry| (entry.show.id.clone(), entry))
        .collect();

    let mut ordered: Vec<LibraryItem> = Vec::with_capacity(matches.len());
    for m in &matches {
        match m {
            SearchMatch::Item(id) => {
                if let Some(item) = item_map.remove(id) {
                    ordered.push(library_item_from_enriched(item));
                }
            }
            SearchMatch::Show(id) => {
                if let Some(entry) = show_map.remove(id) {
                    ordered.push(LibraryItem::Tv(entry));
                }
            }
        }
    }

    Ok(ordered)
}

/// Tie the parallel show hydration into a `tokio::try_join!` future while
/// keeping the episode-batch shared across all callers.
async fn hydrate_shows_shim(
    pool: &SqlitePool,
    show_ids: &[ShowId],
    viewer: Option<UserId>,
) -> Result<Vec<TvShowEntry>, ServiceError> {
    let shows = tv_show::find_by_ids(pool, show_ids).await?;
    hydrate_shows(pool, shows, viewer).await
}

/// Attach the full season → episode subtree to a list of shows.
///
/// Batch-loads every season of the shows and every episode of those seasons
/// in two round-trips, enriches the episodes once, then groups them by season.
/// Preserves the input show order. No flattened watchlist is produced — each
/// show's episodes travel inside its entry.
pub(crate) async fn hydrate_shows(
    pool: &SqlitePool,
    shows: Vec<TvShow>,
    viewer: Option<UserId>,
) -> Result<Vec<TvShowEntry>, ServiceError> {
    let show_ids: Vec<ShowId> = shows.iter().map(|s| s.id.clone()).collect();
    if show_ids.is_empty() {
        return Ok(Vec::new());
    }

    let (seasons_by_show, episodes) = tokio::try_join!(
        async { Ok::<_, ServiceError>(tv_season::find_by_show_ids(pool, &show_ids).await?) },
        async {
            Ok::<_, ServiceError>(media_item::find_episodes_by_show_ids(pool, &show_ids).await?)
        },
    )?;

    // Enrich every episode across all shows in one batch, grouped by season id.
    let enriched_episodes = enrich_items(pool, episodes, viewer).await?;
    let mut episodes_by_season: HashMap<SeasonId, Vec<EnrichedItem>> = HashMap::new();
    for ep in enriched_episodes {
        if let Some(season_id) = &ep.item.season_id {
            episodes_by_season
                .entry(season_id.clone())
                .or_default()
                .push(ep);
        }
    }

    Ok(shows
        .into_iter()
        .map(|show| TvShowEntry {
            seasons: seasons_by_show
                .get(&show.id)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|season| TvSeasonEntry {
                    episodes: episodes_by_season.remove(&season.id).unwrap_or_default(),
                    season,
                })
                .collect(),
            show,
        })
        .collect())
}

/// Classify an enriched item as a movie or music library entry by its
/// album linkage — episodes never reach this path (the union query excludes
/// them at the SQL layer).
fn library_item_from_enriched(item: EnrichedItem) -> LibraryItem {
    if item.item.album_id.is_some() {
        LibraryItem::Music(item)
    } else {
        LibraryItem::Movie(item)
    }
}
