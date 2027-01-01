use super::*;

/// Authenticated detail only. Eligible files include standalone TV library items.
#[derive(Debug, Serialize, ToSchema)]
pub struct WatchedDetailResponse {
    pub eligible: bool,
    /// Current viewer state without a launch, null for missing or non-video items.
    #[schema(required)]
    pub snapshot: Option<crate::routes::dto::PlaybackSyncResponse>,
}

impl WatchedDetailResponse {
    pub fn from_snapshot(
        current: Option<&mariner_core::services::playback::PlaybackSync>,
        viewer: &mariner_core::UserId,
    ) -> Self {
        Self {
            eligible: current.is_some(),
            snapshot: current
                .map(|s| crate::routes::dto::PlaybackSyncResponse::from_sync(s, viewer)),
        }
    }
}

/// A media item with its effective metadata merged in.
#[derive(Debug, Serialize, ToSchema)]
pub struct ItemResponse {
    /// Present on authenticated GET /items/{id} only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub watched: Option<WatchedDetailResponse>,
    pub id: String,
    pub library_id: String,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub missing_since: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    #[schema(required)]
    pub title: Option<String>,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    /// Landscape artwork — the poster stays the universal fallback.
    pub backdrop_url: Option<String>,
    /// True when the payload's artwork is final — the server already walked
    /// the episode → season → show poster chain for this item (the home feed's
    /// continue-watching and favorites lists). The client renders `poster_url`
    /// as-is and skips its own fallback lookups; a null `poster_url` here
    /// means no artwork exists anywhere up the chain. `false` (the default)
    /// on every other surface, where the client-side walk still applies.
    #[schema(required)]
    pub art_chain_resolved: bool,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    /// True when the provider match was auto-selected from ambiguous results
    /// and still needs human review — drives the best-effort badge.
    pub needs_review: bool,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    /// Content rating (e.g. "PG-13", "TV-MA"); NULL when unknown.
    pub content_rating: Option<String>,
    /// Movie tagline (movies only).
    pub tagline: Option<String>,
    /// Release/broadcast status ("Released", "Returning Series", …).
    pub status: Option<String>,
    /// Original language (BCP 47-ish code, e.g. "en").
    pub original_language: Option<String>,
    /// Country of origin.
    pub original_country: Option<String>,
    /// Movie budget in USD (movies only).
    pub budget: Option<i64>,
    /// Movie revenue in USD (movies only).
    pub revenue: Option<i64>,
    /// Normalized Mariner quality score (0–100) aggregated across all sources.
    pub mariner_score: Option<f64>,
    /// Normalized Mariner attention score (0–100) aggregated across all sources.
    pub mariner_popularity: Option<f64>,
    /// Trailers/videos — populated on the item-detail endpoint only (lists
    /// leave it empty; a per-item trailer fetch would N+1 every listing).
    #[schema(required)]
    pub trailers: Vec<TrailerSummary>,
    /// Production companies — populated on the item-detail endpoint only.
    #[schema(required)]
    pub companies: Vec<CompanySummary>,
    /// TV season this episode belongs to; NULL for movies/music.
    pub season_id: Option<String>,
    /// Episode number within its season; NULL for movies/music.
    pub episode_number: Option<i64>,
    /// The show's title — set only on the home feed's `up_next` list, where
    /// the card labels the episode with its show; null elsewhere.
    pub show_title: Option<String>,
    /// The episode's season number — set only on the home feed's `up_next`
    /// list (the `Show · S2E5` context line); null elsewhere.
    pub season_number: Option<i64>,
    /// Album this track belongs to; NULL for movies/TV.
    pub album_id: Option<String>,
    /// Track number within its album; NULL for movies/TV.
    pub track_number: Option<i64>,
    pub has_overrides: bool,
    /// Genres tagged on this item (empty vec if none or not yet enriched).
    #[schema(required)]
    pub genres: Vec<GenreSummary>,
    /// Cast (actors) credited on this item, ordered by billing_order.
    #[schema(required)]
    pub cast: Vec<CastSummary>,
    /// Crew (directors, writers, etc.) credited on this item, ordered by job.
    #[schema(required)]
    pub crew: Vec<CrewSummary>,
    /// Whether the viewer has favorited this item.
    pub favorited: bool,
    /// Resume position in seconds — set only on playback-list responses
    /// (`/continue-watching`); null elsewhere.
    pub position_seconds: Option<f64>,
    /// Item duration in seconds at the time the position was saved — set only
    /// on playback-list responses; null elsewhere.
    pub duration_seconds: Option<f64>,
}

/// A card/listing-sized media item: scalar effective metadata and viewer state
/// only. Detail collections (genres, cast, crew, trailers, companies) live on
/// `ItemResponse` for single-item detail endpoints.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ItemSummaryResponse {
    pub id: String,
    pub library_id: String,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub missing_since: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    #[schema(required)]
    pub title: Option<String>,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    /// Landscape artwork — the poster stays the universal fallback.
    pub backdrop_url: Option<String>,
    /// True when the payload's artwork is final — the server already walked
    /// the episode → season → show poster chain for this item (the home feed's
    /// continue-watching and favorites lists). The client renders `poster_url`
    /// as-is and skips its own fallback lookups; a null `poster_url` here
    /// means no artwork exists anywhere up the chain. `false` (the default)
    /// on every other surface, where the client-side walk still applies.
    #[schema(required)]
    pub art_chain_resolved: bool,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    /// True when the provider match was auto-selected from ambiguous results
    /// and still needs human review — drives the best-effort badge.
    pub needs_review: bool,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    /// Content rating (e.g. "PG-13", "TV-MA"); NULL when unknown.
    pub content_rating: Option<String>,
    /// Movie tagline (movies only).
    pub tagline: Option<String>,
    /// Release/broadcast status ("Released", "Returning Series", …).
    pub status: Option<String>,
    /// Original language (BCP 47-ish code, e.g. "en").
    pub original_language: Option<String>,
    /// Country of origin.
    pub original_country: Option<String>,
    /// Movie budget in USD (movies only).
    pub budget: Option<i64>,
    /// Movie revenue in USD (movies only).
    pub revenue: Option<i64>,
    /// Normalized Mariner quality score (0–100) aggregated across all sources.
    pub mariner_score: Option<f64>,
    /// Normalized Mariner attention score (0–100) aggregated across all sources.
    pub mariner_popularity: Option<f64>,
    /// TV season this episode belongs to; NULL for movies/music.
    pub season_id: Option<String>,
    /// Episode number within its season; NULL for movies/music.
    pub episode_number: Option<i64>,
    /// The show's title — set only on the home feed's `up_next` list, where
    /// the card labels the episode with its show; null elsewhere.
    pub show_title: Option<String>,
    /// The episode's season number — set only on the home feed's `up_next`
    /// list (the `Show · S2E5` context line); null elsewhere.
    pub season_number: Option<i64>,
    /// Album this track belongs to; NULL for movies/TV.
    pub album_id: Option<String>,
    /// Track number within its album; NULL for movies/TV.
    pub track_number: Option<i64>,
    pub has_overrides: bool,
    /// Whether the viewer has favorited this item.
    pub favorited: bool,
    /// Resume position in seconds — set only on playback-list responses
    /// (`/continue-watching`); null elsewhere.
    pub position_seconds: Option<f64>,
    /// Item duration in seconds at the time the position was saved — set only
    /// on playback-list responses; null elsewhere.
    pub duration_seconds: Option<f64>,
}

/// Paginated wrapper for item lists.
#[derive(Debug, Serialize, ToSchema)]
pub struct PaginatedItemsResponse {
    pub items: Vec<ItemSummaryResponse>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
    /// Opaque keyset cursor for the next page; `null` on the last page and on
    /// lists that page by offset only. Pass it back as `cursor`.
    pub next_cursor: Option<String>,
}

impl ItemResponse {
    /// Build an `ItemResponse` from a media item and optional effective metadata.
    ///
    /// When `meta` is `None`, all metadata fields are set to `None` and
    /// `has_overrides` is `false`. This centralises the mapping so that
    /// handlers don't repeat the field-by-field assignment.
    pub fn from_item(item: &MediaItem, meta: Option<&EffectiveMetadata>) -> Self {
        ItemResponse {
            id: item.id.to_string(),
            library_id: item.library_id.to_string(),
            path: item.path.clone(),
            size: item.size,
            mtime: item.mtime,
            missing_since: item.missing_since,
            season_id: item.season_id.as_ref().map(|s| s.to_string()),
            episode_number: item.episode_number,
            // Up-next only; every other surface leaves it null (the same
            // list-specific-field precedent as position_seconds).
            show_title: None,
            season_number: None,
            album_id: item.album_id.as_ref().map(|a| a.to_string()),
            track_number: item.track_number,
            created_at: item.created_at,
            updated_at: item.updated_at,
            // An empty title is the canonical "unnamed" marker for episodes
            // whose provider omitted a name; null lets the client render its
            // own localized fallback from `episode_number`.
            title: meta.and_then(|m| (!m.title.is_empty()).then(|| m.title.clone())),
            year: meta.and_then(|m| m.year),
            runtime: meta.and_then(|m| m.runtime),
            overview: meta.and_then(|m| m.overview.clone()),
            // Served through the local image cache, so presence means "art
            // exists", not "this is the origin URL".
            poster_url: meta
                .and_then(|m| m.poster_url.clone())
                .map(|_| format!("/api/v1/items/{}/images/poster", item.id)),
            backdrop_url: meta
                .and_then(|m| m.backdrop_url.clone())
                .map(|_| format!("/api/v1/items/{}/images/backdrop", item.id)),
            art_chain_resolved: false,
            provider_id: meta.and_then(|m| m.provider_id.clone()),
            provider: meta.and_then(|m| m.provider.clone()),
            needs_review: meta.map(|m| m.needs_review).unwrap_or(false),
            release_date: meta.and_then(|m| m.release_date.clone()),
            vote_average: meta.and_then(|m| m.vote_average),
            vote_count: meta.and_then(|m| m.vote_count),
            content_rating: meta.and_then(|m| m.content_rating.clone()),
            tagline: meta.and_then(|m| m.tagline.clone()),
            status: meta.and_then(|m| m.status.clone()),
            original_language: meta.and_then(|m| m.original_language.clone()),
            original_country: meta.and_then(|m| m.original_country.clone()),
            budget: meta.and_then(|m| m.budget),
            revenue: meta.and_then(|m| m.revenue),
            mariner_score: meta.and_then(|m| m.mariner_score),
            mariner_popularity: meta.and_then(|m| m.mariner_popularity),
            trailers: Vec::new(),
            watched: None,
            companies: Vec::new(),
            has_overrides: meta.map(|m| m.has_overrides).unwrap_or(false),
            genres: Vec::new(),
            cast: Vec::new(),
            crew: Vec::new(),
            favorited: false,
            position_seconds: None,
            duration_seconds: None,
        }
    }

    /// Attach genre summaries to an item response.
    ///
    /// Call after [`ItemResponse::from_item`] when genre data is available. Items without
    /// genres get an empty vec — callers don't need to conditionally call this.
    pub fn with_genres(mut self, genres: Vec<GenreSummary>) -> Self {
        self.genres = genres;
        self
    }

    /// Attach cast summaries to an item response.
    pub fn with_cast(mut self, cast: Vec<CastSummary>) -> Self {
        self.cast = cast;
        self
    }

    /// Attach crew summaries to an item response.
    pub fn with_crew(mut self, crew: Vec<CrewSummary>) -> Self {
        self.crew = crew;
        self
    }

    /// Attach the viewer's favorite state to an item response.
    pub fn with_favorited(mut self, favorited: bool) -> Self {
        self.favorited = favorited;
        self
    }

    /// Attach the saved resume position — used by continue-watching so the
    /// client can render progress bars without a per-item second request.
    pub fn with_playback_position(mut self, position_seconds: f64, duration_seconds: f64) -> Self {
        self.position_seconds = Some(position_seconds);
        self.duration_seconds = Some(duration_seconds);
        self
    }

    /// Attach TV show context — the home feed's up-next list sets it so the
    /// card can label the episode with its show and season. Null elsewhere.
    pub fn with_show_context(mut self, show_title: &str, season_number: i64) -> Self {
        self.show_title = Some(show_title.to_owned());
        self.season_number = Some(season_number);
        self
    }

    /// Mark the payload's artwork as final and apply the home-feed episode
    /// poster fallback: an art-less episode whose season/show carries a poster
    /// gets that row's artwork-cache route, and the client is told the chain
    /// is resolved so it never walks it again (single-request home contract).
    /// The backdrop mirrors the resolved poster when nothing better exists
    ///
    pub fn with_resolved_episode_art(mut self, source: Option<&EpisodeArtSource>) -> Self {
        self.art_chain_resolved = true;
        let route = match source {
            Some(EpisodeArtSource::Season(id)) => {
                Some(format!("/api/v1/seasons/{id}/images/poster"))
            }
            Some(EpisodeArtSource::Show(id)) => Some(format!("/api/v1/shows/{id}/images/poster")),
            // Nothing up the chain carries art: `poster_url` stays null and the
            // client renders the placeholder without any lookup.
            None => None,
        };
        if let Some(route) = route {
            self.poster_url = Some(route);
        }
        if self.backdrop_url.is_none() {
            self.backdrop_url = self.poster_url.clone();
        }
        self
    }

    /// Build an `ItemResponse` from an already-enriched domain item.
    ///
    /// Centralises the domain-to-DTO mapping for enriched items so handlers
    /// never assemble the genre/cast/crew summaries themselves.
    pub fn from_enriched(enriched: &EnrichedItem) -> Self {
        Self::from_enriched_localized(enriched, "en")
    }

    /// Build an item response and select localized title/overview/tagline for
    /// the viewer's resolved UI language (falling back to English).
    pub fn from_enriched_localized(enriched: &EnrichedItem, locale: &str) -> Self {
        let mut response = ItemResponse::from_item(&enriched.item, enriched.metadata.as_ref())
            .with_genres(
                enriched
                    .genres
                    .iter()
                    .map(GenreSummary::from_genre)
                    .collect(),
            )
            .with_cast(
                enriched
                    .cast
                    .iter()
                    .map(|c| {
                        CastSummary::from_cast_with_person_localized(
                            c,
                            enriched.person_translations.get(&c.person_id.to_string()),
                            locale,
                        )
                    })
                    .collect(),
            )
            .with_crew(
                enriched
                    .crew
                    .iter()
                    .map(|c| {
                        CrewSummary::from_crew_with_person_localized(
                            c,
                            enriched.person_translations.get(&c.person_id.to_string()),
                            locale,
                        )
                    })
                    .collect(),
            )
            .with_favorited(enriched.favorited);
        if let Some(meta) = enriched.metadata.as_ref() {
            use mariner_core::localized_value;
            if let Some(value) = localized_value(&meta.translations, "title", locale) {
                response.title = Some(value.to_owned());
            }
            if let Some(value) = localized_value(&meta.translations, "overview", locale) {
                response.overview = Some(value.to_owned());
            }
            if let Some(value) = localized_value(&meta.translations, "tagline", locale) {
                response.tagline = Some(value.to_owned());
            }
        }
        response
    }
}

impl ItemSummaryResponse {
    /// Build a summary item from a media item and optional effective metadata.
    pub fn from_item(item: &MediaItem, meta: Option<&EffectiveMetadata>) -> Self {
        ItemSummaryResponse {
            id: item.id.to_string(),
            library_id: item.library_id.to_string(),
            path: item.path.clone(),
            size: item.size,
            mtime: item.mtime,
            missing_since: item.missing_since,
            season_id: item.season_id.as_ref().map(|s| s.to_string()),
            episode_number: item.episode_number,
            show_title: None,
            season_number: None,
            album_id: item.album_id.as_ref().map(|a| a.to_string()),
            track_number: item.track_number,
            created_at: item.created_at,
            updated_at: item.updated_at,
            title: meta.and_then(|m| (!m.title.is_empty()).then(|| m.title.clone())),
            year: meta.and_then(|m| m.year),
            runtime: meta.and_then(|m| m.runtime),
            overview: meta.and_then(|m| m.overview.clone()),
            poster_url: meta
                .and_then(|m| m.poster_url.clone())
                .map(|_| format!("/api/v1/items/{}/images/poster", item.id)),
            backdrop_url: meta
                .and_then(|m| m.backdrop_url.clone())
                .map(|_| format!("/api/v1/items/{}/images/backdrop", item.id)),
            art_chain_resolved: false,
            provider_id: meta.and_then(|m| m.provider_id.clone()),
            provider: meta.and_then(|m| m.provider.clone()),
            needs_review: meta.map(|m| m.needs_review).unwrap_or(false),
            release_date: meta.and_then(|m| m.release_date.clone()),
            vote_average: meta.and_then(|m| m.vote_average),
            vote_count: meta.and_then(|m| m.vote_count),
            content_rating: meta.and_then(|m| m.content_rating.clone()),
            tagline: meta.and_then(|m| m.tagline.clone()),
            status: meta.and_then(|m| m.status.clone()),
            original_language: meta.and_then(|m| m.original_language.clone()),
            original_country: meta.and_then(|m| m.original_country.clone()),
            budget: meta.and_then(|m| m.budget),
            revenue: meta.and_then(|m| m.revenue),
            mariner_score: meta.and_then(|m| m.mariner_score),
            mariner_popularity: meta.and_then(|m| m.mariner_popularity),
            has_overrides: meta.map(|m| m.has_overrides).unwrap_or(false),
            favorited: false,
            position_seconds: None,
            duration_seconds: None,
        }
    }

    /// Build a summary item from a service-level listing summary.
    pub fn from_summary(summary: &ItemSummary) -> Self {
        Self::from_summary_localized(summary, "en")
    }

    /// Build a summary item with localized display fields for the viewer's UI
    /// language (falling back to English).
    pub fn from_summary_localized(summary: &ItemSummary, locale: &str) -> Self {
        let mut response = ItemSummaryResponse::from_item(&summary.item, summary.metadata.as_ref());
        response.favorited = summary.favorited;
        if let Some(meta) = summary.metadata.as_ref() {
            use mariner_core::localized_value;
            if let Some(value) = localized_value(&meta.translations, "title", locale) {
                response.title = Some(value.to_owned());
            }
            if let Some(value) = localized_value(&meta.translations, "overview", locale) {
                response.overview = Some(value.to_owned());
            }
            if let Some(value) = localized_value(&meta.translations, "tagline", locale) {
                response.tagline = Some(value.to_owned());
            }
        }
        response
    }

    /// Attach the saved resume position — used by continue-watching so the
    /// client can render progress bars without a per-item second request.
    pub fn with_playback_position(mut self, position_seconds: f64, duration_seconds: f64) -> Self {
        self.position_seconds = Some(position_seconds);
        self.duration_seconds = Some(duration_seconds);
        self
    }

    /// Attach TV show context — the home feed's up-next list sets it so the
    /// card can label the episode with its show and season. Null elsewhere.
    pub fn with_show_context(mut self, show_title: &str, season_number: i64) -> Self {
        self.show_title = Some(show_title.to_owned());
        self.season_number = Some(season_number);
        self
    }

    /// Mark the payload's artwork as final and apply the home-feed episode
    /// poster fallback (same contract as `ItemResponse::with_resolved_episode_art`).
    pub fn with_resolved_episode_art(mut self, source: Option<&EpisodeArtSource>) -> Self {
        self.art_chain_resolved = true;
        let route = match source {
            Some(EpisodeArtSource::Season(id)) => {
                Some(format!("/api/v1/seasons/{id}/images/poster"))
            }
            Some(EpisodeArtSource::Show(id)) => Some(format!("/api/v1/shows/{id}/images/poster")),
            None => None,
        };
        if let Some(route) = route {
            self.poster_url = Some(route);
        }
        if self.backdrop_url.is_none() {
            self.backdrop_url = self.poster_url.clone();
        }
        self
    }
}

impl PaginatedItemsResponse {
    /// Build a paginated response from a service-level paginated result.
    pub fn from_result(result: PaginatedItemsResult) -> Self {
        Self::from_result_localized(result, "en")
    }

    pub fn from_result_localized(result: PaginatedItemsResult, locale: &str) -> Self {
        PaginatedItemsResponse {
            items: result
                .items
                .iter()
                .map(|item| ItemSummaryResponse::from_summary_localized(item, locale))
                .collect(),
            total: result.total,
            offset: result.offset,
            limit: result.limit,
            next_cursor: result.next_cursor,
        }
    }
}

/// A structured, type-tagged library entry — the only shape browse/listing
/// surfaces return. A TV entry carries its show summary and total episode
/// count, never its season/episode subtree.
#[derive(Debug, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LibraryItemResponse {
    #[schema(title = "MovieLibraryItem")]
    Movie {
        #[schema(required)]
        item: ItemSummaryResponse,
    },
    #[schema(title = "MusicLibraryItem")]
    Music {
        #[schema(required)]
        item: ItemSummaryResponse,
    },
    #[schema(title = "TvLibraryItem")]
    Tv {
        #[schema(required)]
        show: ShowSummaryResponse,
        #[schema(required)]
        episode_count: i64,
    },
}

impl LibraryItemResponse {
    /// Build a typed library entry from a service-level entry.
    pub fn from_entry(entry: &LibraryItem) -> Self {
        Self::from_entry_localized(entry, "en")
    }

    pub fn from_entry_localized(entry: &LibraryItem, locale: &str) -> Self {
        match entry {
            LibraryItem::Movie(item) => LibraryItemResponse::Movie {
                item: ItemSummaryResponse::from_summary_localized(item, locale),
            },
            LibraryItem::Music(item) => LibraryItemResponse::Music {
                item: ItemSummaryResponse::from_summary_localized(item, locale),
            },
            LibraryItem::Tv(show_entry) => LibraryItemResponse::Tv {
                show: ShowSummaryResponse::from_show(&show_entry.show)
                    .localized(&show_entry.translations, locale),
                episode_count: show_entry.episode_count,
            },
        }
    }
}

/// Paginated structured library entries (movie | music | tv-with-seasons).
#[derive(Debug, Serialize, ToSchema)]
pub struct PaginatedLibraryItemsResponse {
    /// The entries on this page — never a flat pile of mixed media items.
    #[schema(required)]
    pub items: Vec<LibraryItemResponse>,
    /// Total number of matching entries (for pagination).
    #[schema(required)]
    pub total: i64,
    /// Number of entries skipped.
    #[schema(required)]
    pub offset: i64,
    /// Maximum entries on this page.
    #[schema(required)]
    pub limit: i64,
    /// Opaque keyset cursor for the next page; `null` on the last page and on
    /// sorts that page by offset only (multi-key, per-show aggregates).
    pub next_cursor: Option<String>,
}

impl PaginatedLibraryItemsResponse {
    /// Build a structured paginated response from service-level results.
    pub fn from_result(result: PaginatedLibraryResult) -> Self {
        Self::from_result_localized(result, "en")
    }

    pub fn from_result_localized(result: PaginatedLibraryResult, locale: &str) -> Self {
        PaginatedLibraryItemsResponse {
            items: result
                .items
                .iter()
                .map(|entry| LibraryItemResponse::from_entry_localized(entry, locale))
                .collect(),
            total: result.total,
            offset: result.offset,
            limit: result.limit,
            next_cursor: result.next_cursor,
        }
    }
}
