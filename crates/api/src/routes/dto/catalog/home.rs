use super::*;

/// The home feed — every section the home page renders, in one response.
#[derive(Debug, Serialize, ToSchema)]
pub struct HomeResponse {
    /// Every library the viewer can access. Drives the role-aware empty
    /// states and tells the UI whether a library exists but has nothing
    /// presentable yet.
    #[schema(required)]
    pub libraries: Vec<LibraryResponse>,
    /// Featured (hero) entries — newest first, metadata + poster + backdrop
    /// only (a full-bleed hero needs landscape art).
    #[schema(required)]
    pub featured: Vec<LibraryItemResponse>,
    /// Continue-watching — in-progress items, most recent first, each with
    /// its saved resume position. Never artwork-filtered (user action); the
    /// episode → season → show poster fallback is resolved server-side
    /// (`art_chain_resolved`).
    #[schema(required)]
    pub continue_watching: Vec<ItemSummaryResponse>,
    /// Up next — the episode to play next for shows the viewer has finished
    /// at least one episode of, most recently progressed show first. Each
    /// entry carries its show's title and season number so the card can label
    /// it; never artwork-filtered (user action), art chain resolved
    /// server-side. Empty when the viewer has finished nothing.
    #[schema(required)]
    pub up_next: Vec<ItemSummaryResponse>,
    /// The viewer's favorites, newest first, capped for the home rail. Never
    /// artwork-filtered (user action); the episode → season → show poster
    /// fallback is resolved server-side (`art_chain_resolved`).
    #[schema(required)]
    pub favorites: Vec<ItemSummaryResponse>,
    /// One "recently added" row per library — every library, each on its own
    /// row; row items require metadata + a poster.
    #[schema(required)]
    pub recently_added: Vec<HomeLibraryRowResponse>,
}

impl HomeResponse {
    /// Map a composed home feed onto the response DTOs. Takes the feed whole:
    /// three rails share the `Vec<ItemResponse>` type, so a per-rail parameter
    /// list can silently swap two of them.
    pub fn from_feed(feed: &HomeFeed) -> Self {
        Self::from_feed_localized(feed, "en")
    }

    pub fn from_feed_localized(feed: &HomeFeed, locale: &str) -> Self {
        let artwork = &feed.artwork;
        let continue_watching: Vec<ItemSummaryResponse> = feed
            .continue_watching
            .iter()
            .filter_map(|item| {
                let state = feed.continue_states.get(&item.item.id)?;
                let mut response = ItemSummaryResponse::from_summary_localized(item, locale)
                    .with_playback_position(state.position_seconds, state.duration_seconds)
                    .with_resolved_episode_art(artwork.continue_watching.get(&item.item.id));
                if let Some((show_title, season_number)) = feed.continue_context.get(&item.item.id)
                {
                    response = response.with_show_context(show_title, *season_number);
                }
                Some(response)
            })
            .collect();
        let up_next: Vec<ItemSummaryResponse> = feed
            .up_next
            .iter()
            .map(|entry| {
                ItemSummaryResponse::from_summary_localized(&entry.item, locale)
                    .with_resolved_episode_art(artwork.up_next.get(&entry.item.item.id))
                    .with_show_context(&entry.show_title, entry.season_number)
            })
            .collect();
        let favorites: Vec<ItemSummaryResponse> = feed
            .favorites
            .iter()
            .map(|item| {
                ItemSummaryResponse::from_summary_localized(item, locale)
                    .with_resolved_episode_art(artwork.favorites.get(&item.item.id))
            })
            .collect();
        let libraries: Vec<LibraryResponse> = feed
            .libraries
            .iter()
            .map(|with_count| {
                LibraryResponse::from_library(&with_count.library, with_count.item_count)
            })
            .collect();
        let featured: Vec<LibraryItemResponse> = feed
            .featured
            .iter()
            .map(|entry| LibraryItemResponse::from_entry_localized(entry, locale))
            .collect();
        let recently_added: Vec<HomeLibraryRowResponse> = feed
            .rows
            .iter()
            .map(|row| {
                HomeLibraryRowResponse::from_parts(
                    LibraryResponse::from_library(&row.library.library, row.library.item_count),
                    row.recently_added
                        .iter()
                        .map(|entry| LibraryItemResponse::from_entry_localized(entry, locale))
                        .collect(),
                )
            })
            .collect();

        HomeResponse {
            libraries,
            featured,
            continue_watching,
            up_next,
            favorites,
            recently_added,
        }
    }
}
