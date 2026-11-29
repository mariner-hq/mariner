//! Home service — the home-feed read model.
//!
//! One business capability: composing everything the home page renders into a
//! single round trip. It is where the "only presentable content" curation
//! rules live: the
//! handler below it only maps the composed domain snapshot onto DTOs.
//!
//! Rules enforced here:
//! - **Recently added rows** (one per library the viewer can see, never capped
//!   to the first three) contain only entries with metadata AND art; a poster
//!   is sufficient for rows.
//! - **Featured** (the hero) contains only entries with metadata, a poster AND
//!   a backdrop — a full-bleed hero needs landscape art.
//! - **Continue-watching**, **up-next** and **favorites** are user-action lists:
//!   they are not artwork-filtered (an in-progress item without art must stay
//!   resumable; the episode → season → show poster fallback is resolved later at
//!   the DTO layer). They ARE filtered by metadata presence, though — a fully
//!   missing item is hidden everywhere.
//! - **Up next** is omitted entirely when the viewer has finished nothing.
//!
//! The composition deliberately spans several capability services — library,
//! browse, playback, favorites — because the feed is a read-model aggregate of
//! them, never a new source of truth. Each underlying query stays owned by its
//! own service.

use std::collections::HashMap;

use crate::services::browse::{BrowseService, LibraryItem};
use crate::services::error::ServiceError;
use crate::services::favorite::FavoriteService;
use crate::services::item::{EnrichedItem, EpisodeArtSource, ItemService};
use crate::services::library::{LibraryService, LibraryWithCount};
use crate::services::playback::PlaybackService;
use crate::services::viewer::Viewer;
use crate::ItemId;
use crate::UserId;
use mariner_db::models::browse_query::{SortDirection, SortField, SortKey};
use mariner_db::models::{profile, profile_preference, PlaybackState};
use sqlx::SqlitePool;

use super::home_ordering::{rank, RankInput};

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
/// entries, plus the resolved artwork for its flat rails. The HTTP layer only
/// maps this onto DTOs.
pub struct HomeFeed {
    /// Every library the viewer can access. Drives the role-aware empty
    /// states and tells the UI whether a library exists but has nothing
    /// presentable yet.
    pub libraries: Vec<LibraryWithCount>,
    /// One recently-added row per library with presentable content.
    pub rows: Vec<HomeRow>,
    /// Featured (hero) entries — ordered by the viewer's home-ordering policy
    /// only, capped at [`FEATURED_LIMIT`].
    pub featured: Vec<LibraryItem>,
    /// In-progress items in resume order (most recent first). Never
    /// artwork-filtered (user action). Pairs with [`HomeFeed::continue_states`]
    /// by item id.
    pub continue_watching: Vec<EnrichedItem>,
    /// The saved resume state per in-progress item — matched to
    /// [`HomeFeed::continue_watching`] by id, never by position.
    pub continue_states: HashMap<ItemId, PlaybackState>,
    /// The `(show_title, season_number)` anchor per continue-watching episode,
    /// so the card labels it with the show instead of a bare episode title.
    pub continue_context: HashMap<ItemId, (String, i64)>,
    /// The viewer's favorites, newest first, capped at [`FAVORITES_LIMIT`].
    /// Never artwork-filtered (user action).
    pub favorites: Vec<EnrichedItem>,
    /// Up next — the episode to play next for shows the viewer has finished
    /// at least one episode of, most recently progressed show first, each with
    /// the show context its card labels it with. Never artwork-filtered (user
    /// action).
    pub up_next: Vec<UpNextEntry>,
    /// Episode → season → show poster fallback per flat rail, keyed by item id,
    /// so each rail ships fully self-contained.
    pub artwork: HomeArtwork,
}

/// The resolved artwork for the home feed's flat item lists — one map per rail.
pub struct HomeArtwork {
    pub continue_watching: HashMap<ItemId, EpisodeArtSource>,
    pub up_next: HashMap<ItemId, EpisodeArtSource>,
    pub favorites: HashMap<ItemId, EpisodeArtSource>,
}

/// One up-next recommendation: the episode plus the context that labels it.
pub struct UpNextEntry {
    /// The episode to play next.
    pub item: EnrichedItem,
    /// The show the episode belongs to.
    pub show_title: String,
    /// The episode's season number.
    pub season_number: i64,
}

/// Home-feed composition: aggregates the library/browse/playback/favorites
/// read paths into the one snapshot the home endpoint serves.
#[derive(Clone)]
pub struct HomeService {
    library: LibraryService,
    browse: BrowseService,
    item: ItemService,
    playback: PlaybackService,
    favorite: FavoriteService,
    /// The profile-preference lookup reads from here directly (the composed
    /// services keep their pools private).
    pool: SqlitePool,
}

/// How the discovery surfaces are ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HomeOrderingChoice {
    /// Deterministic cold-start rank (quality + popularity + recency + diversity).
    Smart,
    /// Plain newest-first — the opt-out for anyone who prefers it.
    Recent,
}

/// The default declared by the preference registry — the single source of
/// truth for it. Never hardcode a second default here.
fn default_home_ordering() -> String {
    crate::profile::preferences::find_preference_def(crate::profile::preferences::HOME_ORDERING_KEY)
        .map(crate::profile::preferences::default_value)
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn ordering_from(value: Option<&str>) -> HomeOrderingChoice {
    match value {
        Some("recent") => HomeOrderingChoice::Recent,
        _ => HomeOrderingChoice::Smart,
    }
}

impl HomeService {
    /// Create the home service over the capability services it composes.
    pub fn new(
        pool: SqlitePool,
        library: LibraryService,
        browse: BrowseService,
        item: ItemService,
        playback: PlaybackService,
        favorite: FavoriteService,
    ) -> Self {
        Self {
            library,
            browse,
            item,
            playback,
            favorite,
            pool,
        }
    }

    /// The viewer profile's home-ordering choice, defaulting to the preference
    /// registry's default.
    async fn ordering_choice(&self, user_id: &UserId) -> HomeOrderingChoice {
        let profile = match profile::find_by_user_id(&self.pool, user_id.clone()).await {
            Ok(profile) => profile,
            Err(error) => {
                tracing::warn!(%error, "home ordering: profile lookup failed, using default");
                return ordering_from(Some(default_home_ordering().as_str()));
            }
        };
        let stored = match profile_preference::find_by_key(
            &self.pool,
            profile.id,
            crate::profile::preferences::HOME_ORDERING_KEY,
        )
        .await
        {
            Ok(stored) => stored,
            Err(error) => {
                tracing::warn!(%error, "home ordering: preference read failed, using default");
                return ordering_from(Some(default_home_ordering().as_str()));
            }
        };
        let value = stored
            .and_then(|stored| serde_json::from_str::<serde_json::Value>(&stored.value).ok())
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(default_home_ordering);
        ordering_from(Some(value.as_str()))
    }

    /// Compose the full home feed for a viewer.
    ///
    /// Every rail is scoped by the same `Viewer` the browse surfaces use — the
    /// parental ceiling and the library grants — so the home screen can
    /// never show a card the corresponding listing would hide.
    pub async fn compose(&self, viewer: &Viewer) -> Result<HomeFeed, ServiceError> {
        let user_id =
            viewer
                .user_id
                .clone()
                .ok_or(mariner_db::models::ModelError::InvalidModel(
                    "the home feed requires an authenticated viewer",
                ))?;
        let is_admin = viewer.is_admin;
        let restriction = viewer.restriction();

        // Libraries the viewer can see — the rows iterate every one of them.
        let libraries = self.library.list_all(is_admin, &user_id).await?;

        // Per-library recently added rows + the featured union, from one scan
        // of each library. Filtering happens on the domain entries first, so
        // the caller only ever maps entries that will be served.
        let mut rows: Vec<HomeRow> = Vec::with_capacity(libraries.len());
        let mut featured_pool: Vec<LibraryItem> = Vec::new();
        for with_count in &libraries {
            let page = self
                .browse
                .query_entries_for_library(
                    with_count.library.id.clone(),
                    0,
                    ROW_SCAN,
                    vec![SortKey {
                        field: SortField::Added,
                        direction: SortDirection::Desc,
                    }],
                    viewer,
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

        // Featured: the best entries across every library that carry metadata
        // + poster + backdrop, ordered by the viewer profile's chosen policy
        // (smart cold-start rank, or plain newest-first).
        let featured: Vec<LibraryItem> = match self.ordering_choice(&user_id).await {
            HomeOrderingChoice::Recent => {
                let mut newest = featured_pool;
                newest.sort_by_key(entry_updated_at);
                newest.reverse();
                newest.truncate(FEATURED_LIMIT);
                newest
            }
            HomeOrderingChoice::Smart => {
                let now = crate::util::now_secs()?;
                let inputs: Vec<RankInput> = featured_pool.iter().map(entry_rank_input).collect();
                rank(&inputs, now)
                    .into_iter()
                    .take(FEATURED_LIMIT)
                    .map(|index| featured_pool[index].clone())
                    .collect()
            }
        };

        // Continue-watching — same join semantics as /continue-watching
        // (states to items by id, never by position; ids that no longer
        // resolve are dropped when the caller pairs them).
        let states = self
            .playback
            .continue_watching(user_id.clone(), is_admin, restriction)
            .await?;
        let item_ids: Vec<ItemId> = states.iter().map(|s| s.media_item_id.clone()).collect();
        let continue_watching: Vec<EnrichedItem> = self
            .item
            .get_items_in_order(item_ids, Some(user_id.clone()))
            .await?
            .into_iter()
            .filter(|entry| entry.metadata_presentable())
            .collect();
        let continue_ids: std::collections::HashSet<ItemId> = continue_watching
            .iter()
            .map(|entry| entry.item.id.clone())
            .collect();
        let continue_states: HashMap<ItemId, PlaybackState> = states
            .into_iter()
            .filter(|state| continue_ids.contains(&state.media_item_id))
            .map(|state| (state.media_item_id.clone(), state))
            .collect();

        // Up next — the playback service owns the sequence walk; this composer
        // enriches the recommendations and pairs each with its show context.
        let recommendations = self
            .playback
            .up_next(user_id.clone(), is_admin, restriction)
            .await?;
        let recommendation_ids: Vec<ItemId> = recommendations
            .iter()
            .map(|entry| entry.item_id.clone())
            .collect();
        let mut enriched: HashMap<ItemId, EnrichedItem> = self
            .item
            .get_items_in_order(recommendation_ids, Some(user_id.clone()))
            .await?
            .into_iter()
            .map(|item| (item.item.id.clone(), item))
            .collect();
        let up_next: Vec<UpNextEntry> = recommendations
            .into_iter()
            .filter_map(|entry| {
                let item = enriched.remove(&entry.item_id)?;
                item.metadata_presentable().then_some(UpNextEntry {
                    item,
                    show_title: entry.show_title,
                    season_number: entry.season_number,
                })
            })
            .collect();

        // Favorites rail — the same service, viewer, and gating as /favorites.
        let favorites = self.favorite.list(viewer, 0, FAVORITES_LIMIT).await?.items;

        // Resolve each flat rail's episode → season → show poster fallback in one
        // batched pass per rail, so the response needs no follow-up requests.
        let continue_context = self
            .item
            .resolve_episode_show_context(&continue_watching)
            .await?;
        let artwork = HomeArtwork {
            continue_watching: self
                .item
                .resolve_episode_poster_fallback(&continue_watching)
                .await?,
            up_next: self
                .item
                .resolve_episode_poster_fallback(up_next.iter().map(|entry| &entry.item))
                .await?,
            favorites: self
                .item
                .resolve_episode_poster_fallback(&favorites)
                .await?,
        };

        Ok(HomeFeed {
            libraries,
            rows,
            featured,
            continue_watching,
            continue_states,
            continue_context,
            favorites,
            up_next,
            artwork,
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
            item.metadata_presentable()
                && item
                    .metadata
                    .as_ref()
                    .is_some_and(|m| has_art(&m.poster_url, &m.backdrop_url))
        }
        LibraryItem::Tv(entry) => {
            !entry.show.title.trim().is_empty()
                && has_art(&entry.show.poster_url, &entry.show.backdrop_url)
        }
    }
}

/// The cold-start ranking inputs for one domain entry — its normalized scores,
/// recency, and library (the diversity key).
fn entry_rank_input(entry: &LibraryItem) -> RankInput {
    match entry {
        LibraryItem::Movie(item) | LibraryItem::Music(item) => RankInput {
            library_id: item.item.library_id.to_string(),
            quality: item.metadata.as_ref().and_then(|m| m.mariner_score),
            popularity: item.metadata.as_ref().and_then(|m| m.mariner_popularity),
            updated_at: item.item.updated_at,
        },
        LibraryItem::Tv(entry) => RankInput {
            library_id: entry.show.library_id.to_string(),
            quality: entry.show.mariner_score,
            popularity: entry.show.mariner_popularity,
            updated_at: entry.show.updated_at,
        },
    }
}

/// Newest-first recency of a domain entry — the "recent" ordering opt-out.
fn entry_updated_at(entry: &LibraryItem) -> i64 {
    match entry {
        LibraryItem::Movie(item) | LibraryItem::Music(item) => item.item.updated_at,
        LibraryItem::Tv(entry) => entry.show.updated_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::browse::BrowseService;
    use crate::services::favorite::FavoriteService;
    use crate::services::item::ItemService;
    use crate::services::library::LibraryService;
    use crate::services::playback::PlaybackService;
    use crate::test_support::{self, TestDb};

    fn service(db: &TestDb) -> HomeService {
        HomeService::new(
            db.pool.clone(),
            LibraryService::new(db.pool.clone()),
            BrowseService::new(db.pool.clone()),
            ItemService::new(db.pool.clone()),
            PlaybackService::new(db.pool.clone()),
            FavoriteService::new(db.pool.clone()),
        )
    }

    #[tokio::test]
    async fn ordering_defaults_to_smart_and_honours_recent() {
        let db = test_support::test_db().await;
        let user = test_support::seed_user(&db.handle, "viewer", false).await;
        let home = service(&db);
        assert_eq!(
            home.ordering_choice(&user.id).await,
            HomeOrderingChoice::Smart
        );

        let profile = mariner_db::models::profile::find_by_user_id(&db.pool, user.id.clone())
            .await
            .expect("seeded user has a profile");
        mariner_db::models::profile_preference::upsert(
            &db.handle,
            profile.id,
            crate::profile::preferences::HOME_ORDERING_KEY,
            "\"recent\"",
            test_support::now_secs(),
        )
        .await
        .expect("set preference");

        assert_eq!(
            home.ordering_choice(&user.id).await,
            HomeOrderingChoice::Recent
        );
    }
}
