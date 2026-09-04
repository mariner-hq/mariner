//! Home service — the home-feed read model.
//!
//! One business capability: composing everything the home page renders into a
//! single round trip. It is where the "only presentable content" curation
//! rules live (ADR-022 — use cases belong in services, not handlers): the
//! handler below it only maps the composed domain snapshot onto DTOs.
//!
//! Rules enforced here:
//! - **Recently added rows** (one per library the viewer can see, never capped
//!   to the first three) contain only entries with metadata AND art; a poster
//!   is sufficient for rows.
//! - **Featured** (the hero) contains only entries with metadata, a poster AND
//!   a backdrop — a full-bleed hero needs landscape art.
//! - **Continue-watching** and **favorites** are user-action lists and are
//!   deliberately NOT filtered: if the user started watching something without
//!   artwork it must still be fetchable and resumable. Their episode → season →
//!   show poster fallback is resolved later, at the DTO layer, so the response
//!   stays fully self-contained (`art_chain_resolved`).
//!
//! The composition deliberately spans several capability services — library,
//! browse, playback, favorites — because the feed is a read-model aggregate of
//! them, never a new source of truth. Each underlying query stays owned by its
//! own service (ADR-027).

use std::collections::HashMap;

use crate::domain::{ItemId, UserId};
use crate::models::media_item::LibraryItemSort;
use crate::models::PlaybackState;
use crate::parental::ContentRestriction;
use crate::services::browse::{BrowseService, EnrichedItem, LibraryItem};
use crate::services::error::ServiceError;
use crate::services::favorite::FavoriteService;
use crate::services::library::{LibraryService, LibraryWithCount};
use crate::services::playback::PlaybackService;

/// Entries fetched per library before the artwork filter — the rows want ≤
/// [`ROW_LIMIT`] with art and the featured union needs backdrops on top, so
/// the scan deliberately over-fetches a little (the poster rule usually
/// passes far more than the cap).
const ROW_SCAN: i64 = 24;
/// Per-library "recently added" row cap after filtering.
const ROW_LIMIT: usize = 8;
/// Featured (hero) slide cap.
const FEATURED_LIMIT: usize = 6;
/// Home favorites-rail cap — the rail is a slice; the /favorites page stays
/// fully paginated on its own endpoint.
const FAVORITES_LIMIT: i64 = 12;

/// One library's "recently added" home row — the library plus its newest
/// presentable entries. Empty rows are omitted from the feed entirely.
pub struct HomeRow {
    /// The library this row belongs to (its name titles the row in the UI).
    pub library: LibraryWithCount,
    /// The library's newest presentable entries (metadata + art), newest
    /// first, capped at [`ROW_LIMIT`].
    pub recently_added: Vec<LibraryItem>,
}

/// The composed home feed — every section the home page renders, as domain
/// entries. The HTTP layer maps this onto DTOs (and resolves the episode-art
/// fallback for the two flat item lists).
pub struct HomeFeed {
    /// Every library the viewer can access. Drives the role-aware empty
    /// states and tells the UI whether a library exists but has nothing
    /// presentable yet.
    pub libraries: Vec<LibraryWithCount>,
    /// One recently-added row per library with presentable content.
    pub rows: Vec<HomeRow>,
    /// Featured (hero) entries — newest first, metadata + poster + backdrop
    /// only, capped at [`FEATURED_LIMIT`].
    pub featured: Vec<LibraryItem>,
    /// In-progress items in resume order (most recent first). Never
    /// artwork-filtered (user action). Pairs with [`HomeFeed::continue_states`]
    /// by item id.
    pub continue_watching: Vec<EnrichedItem>,
    /// The saved resume state per in-progress item — matched to
    /// [`HomeFeed::continue_watching`] by id, never by position.
    pub continue_states: HashMap<ItemId, PlaybackState>,
    /// The viewer's favorites, newest first, capped at [`FAVORITES_LIMIT`].
    /// Never artwork-filtered (user action).
    pub favorites: Vec<EnrichedItem>,
}

/// Home-feed composition: aggregates the library/browse/playback/favorites
/// read paths into the one snapshot the home endpoint serves.
#[derive(Clone)]
pub struct HomeService {
    library: LibraryService,
    browse: BrowseService,
    playback: PlaybackService,
    favorite: FavoriteService,
}

impl HomeService {
    /// Create the home service over the capability services it composes.
    pub fn new(
        library: LibraryService,
        browse: BrowseService,
        playback: PlaybackService,
        favorite: FavoriteService,
    ) -> Self {
        Self {
            library,
            browse,
            playback,
            favorite,
        }
    }

    /// Compose the full home feed for a viewer.
    ///
    /// `restriction` excludes restricted content the same way every other
    /// browse surface does; `is_admin`/`viewer` enforce the MAR-033 grants
    /// model on the library list.
    pub async fn compose(
        &self,
        viewer: &UserId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<HomeFeed, ServiceError> {
        // Libraries the viewer can see — the rows iterate every one of them.
        let libraries = self.library.list_all(is_admin, viewer).await?;

        // Per-library recently added rows + the featured union, from one scan
        // of each library. Filtering happens on the domain entries first, so
        // the caller only ever maps entries that will be served.
        let mut rows: Vec<HomeRow> = Vec::with_capacity(libraries.len());
        let mut featured_pool: Vec<LibraryItem> = Vec::new();
        for with_count in &libraries {
            let page = self
                .browse
                .list_library_entries(
                    with_count.library.id.clone(),
                    0,
                    ROW_SCAN,
                    LibraryItemSort::Added,
                    restriction,
                    Some(viewer.clone()),
                    is_admin,
                )
                .await?;

            let row_items: Vec<LibraryItem> = page
                .items
                .iter()
                .filter(|entry| entry_presentable(entry, false))
                .take(ROW_LIMIT)
                .cloned()
                .collect();
            if !row_items.is_empty() {
                rows.push(HomeRow {
                    library: with_count.clone(),
                    recently_added: row_items,
                });
            }

            featured_pool.extend(
                page.items
                    .iter()
                    .filter(|entry| entry_presentable(entry, true))
                    .cloned(),
            );
        }

        // Featured: the newest entries across every library that carry
        // metadata + poster + backdrop.
        featured_pool.sort_by_key(entry_updated_at);
        featured_pool.reverse();
        featured_pool.truncate(FEATURED_LIMIT);

        // Continue-watching — same join semantics as /continue-watching
        // (states to items by id, never by position; ids that no longer
        // resolve are dropped when the caller pairs them).
        let states = self
            .playback
            .continue_watching(viewer.clone(), is_admin, restriction)
            .await?;
        let item_ids: Vec<ItemId> = states.iter().map(|s| s.media_item_id.clone()).collect();
        let continue_watching = self
            .browse
            .get_items_in_order(item_ids, Some(viewer.clone()))
            .await?;
        let continue_states: HashMap<ItemId, PlaybackState> = states
            .into_iter()
            .map(|state| (state.media_item_id.clone(), state))
            .collect();

        // Favorites rail — same enrichment path as /favorites, capped.
        let favorites = self
            .favorite
            .list(viewer.clone(), 0, FAVORITES_LIMIT, restriction)
            .await?
            .items;

        Ok(HomeFeed {
            libraries,
            rows,
            featured: featured_pool,
            continue_watching,
            continue_states,
            favorites,
        })
    }
}

/// Whether a library entry may surface on a curated home surface.
/// `require_backdrop` is the featured (hero) rule — a full-bleed hero needs
/// landscape art; rows only need any art. Applied on the domain rows BEFORE
/// the DTO layer, so un-presentable entries never pay for their DTOs and the
/// response only ever contains what the UI will render.
fn entry_presentable(entry: &LibraryItem, require_backdrop: bool) -> bool {
    let has_art = |poster: &Option<String>, backdrop: &Option<String>| match require_backdrop {
        false => poster.is_some() || backdrop.is_some(),
        true => poster.is_some() && backdrop.is_some(),
    };
    match entry {
        LibraryItem::Movie(item) | LibraryItem::Music(item) => {
            let Some(metadata) = &item.metadata else {
                return false;
            };
            !metadata.title.trim().is_empty()
                && has_art(&metadata.poster_url, &metadata.backdrop_url)
        }
        LibraryItem::Tv(entry) => {
            !entry.show.title.trim().is_empty()
                && has_art(&entry.show.poster_url, &entry.show.backdrop_url)
        }
    }
}

/// Newest-first recency of a domain entry — the sort key for the featured
/// union across libraries.
fn entry_updated_at(entry: &LibraryItem) -> i64 {
    match entry {
        LibraryItem::Movie(item) | LibraryItem::Music(item) => item.item.updated_at,
        LibraryItem::Tv(entry) => entry.show.updated_at,
    }
}
