//! Browse service — the paginated listing engine over the items ∪ shows union.
//!
//! Item detail and technical-info reads live on their own services; their types
//! are re-exported here so the historical `services::browse` paths keep working.

use crate::services::ServiceError;
use crate::services::access;
use crate::services::mount_health::MountHealth;
use crate::services::viewer::Viewer;
use crate::{GenreId, ItemId, LibraryId, PersonId, SeasonId, ShowId, UserId};
use mariner_db::models::SearchMatch;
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
use sqlx::SqlitePool;
use std::collections::HashMap;

pub use super::item::{EnrichedItem, EpisodeArtSource};
pub use super::technical_info::TechnicalInfoDetail;

// Re-exported so the listing services keep their historical import path.
pub(crate) use crate::services::item::{enrich_items, enrich_items_in_order};

#[derive(Debug, Clone)]
pub struct PaginatedItemsResult {
    pub items: Vec<EnrichedItem>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
    /// Keyset cursor for the next page — `None` on the last page and offset-only paths.
    pub next_cursor: Option<String>,
}

/// One browsable library entry. A TV entry carries its full show → seasons →
/// episodes subtree, so its episodes never spill into a movie/music listing.
#[derive(Debug, Clone)]
pub enum LibraryItem {
    Movie(EnrichedItem),
    Music(EnrichedItem),
    Tv(TvShowEntry),
}

#[derive(Debug, Clone)]
pub struct TvShowEntry {
    pub show: TvShow,
    pub seasons: Vec<TvSeasonEntry>,
    pub translations: mariner_db::models::metadata_translation::TranslationMap,
    pub season_translations:
        HashMap<SeasonId, mariner_db::models::metadata_translation::TranslationMap>,
}

#[derive(Debug, Clone)]
pub struct TvSeasonEntry {
    pub season: TvSeason,
    pub episodes: Vec<EnrichedItem>,
    pub translations: mariner_db::models::metadata_translation::TranslationMap,
}

#[derive(Debug, Clone)]
pub struct PaginatedLibraryResult {
    /// The entries on this page, in title order across kinds.
    pub items: Vec<LibraryItem>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
    /// Keyset cursor for the next page — `None` on the last page and on sorts
    /// the engine cannot serve (use `offset` there).
    pub next_cursor: Option<String>,
}

/// Item browsing: paginated listing by library/genre/person and the compound engine.
#[derive(Clone)]
pub struct BrowseService {
    pool: SqlitePool,
    /// Optional per-library mount circuit breaker. The binary attaches the shared
    /// registry so a listing against a dead mount fails with 503 instead of serving
    /// an empty page or parking another blocking-pool thread.
    mount_health: Option<MountHealth>,
}

impl BrowseService {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            mount_health: None,
        }
    }

    pub fn with_mount_health(mut self, mount_health: MountHealth) -> Self {
        self.mount_health = Some(mount_health);
        self
    }

    /// A scope adapter over [`Self::query_entries`]: the listing and
    /// `POST /browse {scope: library}` share one predicate, so grid, total, and
    /// gating cannot drift. An unknown or ungranted library is a 404 — the
    /// engine's `allowed` conjunct would otherwise report an empty page.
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

    /// The caller must already have validated the library; the engine still
    /// applies the visibility/rating predicate. This only removes the redundant
    /// `find_by_id` + `can_access_library` round-trips on fan-out paths.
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

    /// [`Self::list_library_entries`] with an optional compound filter.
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
        if let Some(user_id) = &viewer.user_id
            && !access::can_access_library(&self.pool, viewer.is_admin, user_id, &library_id)
                .await?
        {
            return Err(ModelError::LibraryNotFound(library_id.to_string()).into());
        }
        // Fail fast on a library whose mount the circuit breaker has opened: the DB
        // row exists, but listing it would serve an empty page or drive a read
        // against a dead mount. Browse only reads the cached verdict, never probes.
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

    /// A scope adapter over [`Self::query_entries`], so the genre grid and
    /// `POST /browse {scope: genre}` can never disagree. A missing genre is a 404.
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

    /// Items a person is credited in (cast or crew); TV hits surface as their
    /// full show entry. A missing person is a 404.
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

    /// The unified listing behind library, genre, person, and collection browse;
    /// page and total come from one predicate. `Favorites` is rejected here — it
    /// is file-level and uses [`Self::query_favorites`].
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

    /// The total for the same predicate [`Self::query_entries`] pages over.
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

    /// The flat, file-level counterpart of [`Self::query_entries`].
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
                // The favorites path reads media_items only; a show match means
                // the predicate drifted.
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

/// Hydrate a union page into ordered [`LibraryItem`] entries, preserving title
/// order: items become Movie/Music, shows become `Tv` with their season →
/// episode subtree attached (never flattened). `viewer` stamps `favorited`;
/// `None` (a guest share token) yields false.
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

/// Tie show hydration into `try_join!` while keeping the episode batch shared.
async fn hydrate_shows_shim(
    pool: &SqlitePool,
    show_ids: &[ShowId],
    viewer: Option<UserId>,
) -> Result<Vec<TvShowEntry>, ServiceError> {
    let shows = tv_show::find_by_ids(pool, show_ids).await?;
    hydrate_shows(pool, shows, viewer).await
}

/// Attach the full season → episode subtree in two round-trips, enriching the
/// episodes once and grouping by season. Preserves the input show order.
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

    let enriched_episodes = enrich_items(pool, episodes, viewer).await?;
    let show_id_strings: Vec<String> = show_ids.iter().map(|id| id.to_string()).collect();
    let mut show_translations: HashMap<
        String,
        mariner_db::models::metadata_translation::TranslationMap,
    > = mariner_db::models::metadata_translation::find_for_entities(pool, "show", &show_id_strings)
        .await?;
    let season_id_strings: Vec<String> = seasons_by_show
        .values()
        .flatten()
        .map(|season| season.id.to_string())
        .collect();
    let mut season_translations: HashMap<
        String,
        mariner_db::models::metadata_translation::TranslationMap,
    > = mariner_db::models::metadata_translation::find_for_entities(
        pool,
        "season",
        &season_id_strings,
    )
    .await?;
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
        .map(|show| {
            let translations = show_translations
                .remove(&show.id.to_string())
                .unwrap_or_default();
            let seasons: Vec<TvSeasonEntry> = seasons_by_show
                .get(&show.id)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|season| {
                    let translations = season_translations
                        .remove(&season.id.to_string())
                        .unwrap_or_default();
                    TvSeasonEntry {
                        episodes: episodes_by_season.remove(&season.id).unwrap_or_default(),
                        season,
                        translations,
                    }
                })
                .collect();
            let mut season_translations = HashMap::new();
            for entry in &seasons {
                season_translations.insert(entry.season.id.clone(), entry.translations.clone());
            }
            TvShowEntry {
                seasons,
                show,
                translations,
                season_translations,
            }
        })
        .collect())
}

/// Classify by album linkage; episodes never reach this path (excluded at SQL).
fn library_item_from_enriched(item: EnrichedItem) -> LibraryItem {
    if item.item.album_id.is_some() {
        LibraryItem::Music(item)
    } else {
        LibraryItem::Movie(item)
    }
}
