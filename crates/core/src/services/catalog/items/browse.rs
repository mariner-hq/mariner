//! Browse service — item listing and enrichment.
//!
//! One business capability: the paginated listing engine. It owns the compound
//! [`BrowseQuery`] over the items ∪ shows union plus the scope adapters
//! (library, genre, person, collection) and the flat favorites listing, each
//! hydrating the same batch enrichment round-trip.
//!
//! Single-item detail lives on [`crate::services::item::ItemService`] and
//! technical-info reads on
//! [`crate::services::technical_info::TechnicalInfoService`]; this module
//! re-exports their data types so the historical
//! `services::browse::{EnrichedItem, EpisodeArtSource, TechnicalInfoDetail}`
//! paths keep working.

use crate::services::access;
use crate::services::mount_health::MountHealth;
use crate::services::viewer::Viewer;
use crate::services::ServiceError;
use crate::{GenreId, ItemId, LibraryId, PersonId, SeasonId, ShowId, UserId};
use mariner_db::models::browse_query::{
    self, BrowseParams, BrowseQuery, BrowseScope, FilterNode, SortKey,
};
use mariner_db::models::error::ModelError;
use mariner_db::models::genre;
use mariner_db::models::library;
use mariner_db::models::media_item;
use mariner_db::models::person;
use mariner_db::models::tv_season::{self, TvSeason};
use mariner_db::models::tv_show::{self, TvShow};
use mariner_db::models::SearchMatch;
use sqlx::SqlitePool;
use std::collections::HashMap;

pub use super::item::{EnrichedItem, EpisodeArtSource};
pub use super::technical_info::TechnicalInfoDetail;

// Shared enrichment helpers, re-exported here so the listing services keep
// their historical `services::browse::enrich_items` import path.
pub(crate) use crate::services::item::{enrich_items, enrich_items_in_order};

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
    /// Opaque keyset cursor for the next page — `None` on the last page and on
    /// paths/sorts that page by offset only.
    pub next_cursor: Option<String>,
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
    /// Opaque keyset cursor for the next page — `None` on the last page and on
    /// sorts the keyset engine cannot serve (use `offset` there).
    pub next_cursor: Option<String>,
}

/// Item browsing capability: paginated listing by library/genre/person and
/// the compound query engine, each with batch enrichment.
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
                cursor: None,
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
                cursor: None,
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
        let (page, total) = tokio::try_join!(
            browse_query::browse_page(&self.pool, &params),
            browse_query::count_browse_matches(&self.pool, &params),
        )?;
        let items = hydrate_union_entries(&self.pool, page.matches, viewer.user_id.clone()).await?;
        Ok(PaginatedLibraryResult {
            items,
            total,
            offset: query.offset,
            limit: query.limit,
            next_cursor: page.next_cursor,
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
        let (page, total) = tokio::try_join!(
            browse_query::browse_favorite_page(&self.pool, &params, &user_id),
            browse_query::count_favorite_matches(&self.pool, &params, &user_id),
        )?;
        let ids = page
            .matches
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
        let items = enrich_items_in_order(&self.pool, ids, viewer.user_id.clone()).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset: query.offset,
            limit: query.limit,
            next_cursor: page.next_cursor,
        })
    }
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
