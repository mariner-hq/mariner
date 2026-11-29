use super::*;

use mariner_core::services::collection::CollectionWithCount;
use mariner_core::services::{
    DetectedFolder, EnrichedItem, EpisodeArtSource, HomeFeed, LibraryItem, PaginatedItemsResult,
    PaginatedLibraryResult, SearchResult, TvSeasonEntry, TvShowEntry,
};
use mariner_core::Album;
use mariner_core::Artist;
use mariner_core::Collection;
use mariner_core::ItemId;
use mariner_core::Library;
use mariner_core::MediaImage;
use mariner_core::MediaItem;
use mariner_core::MediaMetadata;
use mariner_core::Person;
use mariner_core::PersonId;
use mariner_core::SmartPlaylist;
use mariner_core::Trailer;
use mariner_core::TvSeason;
use mariner_core::TvShow;
use mariner_core::{AggregatedCast, AggregatedCrew, CastWithPerson, CrewWithPerson};
use mariner_core::{Company, FilterNode, Genre, GenreArtwork};
use mariner_core::{EffectiveMetadata, MetadataOverride};
use serde::Deserialize;
use serde::Serialize;
use utoipa::ToSchema;
/// Lightweight genre reference for embedding in item responses.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GenreSummary {
    pub id: String,
    pub name: String,
}

impl GenreSummary {
    /// Build from a domain genre.
    pub fn from_genre(genre: &Genre) -> Self {
        GenreSummary {
            id: genre.id.to_string(),
            name: genre.name.clone(),
        }
    }
}

/// Local cache route for a person's headshot — presence
/// in a DTO means "this person has a headshot", not "this is the origin URL";
/// the route serves cached bytes, fills itself on miss, or 302s to the
/// stored origin URL (same contract as item/show/season artwork).
fn person_headshot_route(person_id: &PersonId) -> String {
    format!("/api/v1/people/{person_id}/images/headshot")
}

/// Lightweight cast reference for embedding in item responses.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CastSummary {
    pub id: String,
    pub person_id: String,
    pub name: String,
    pub character_name: Option<String>,
    pub headshot_url: Option<String>,
    pub billing_order: Option<i64>,
}

impl CastSummary {
    /// Build from a domain cast-with-person join row.
    pub fn from_cast_with_person(c: &CastWithPerson) -> Self {
        CastSummary {
            id: c.id.to_string(),
            person_id: c.person_id.to_string(),
            name: c.name.clone(),
            character_name: c.character_name.clone(),
            headshot_url: c
                .headshot_url
                .clone()
                .map(|_| person_headshot_route(&c.person_id)),
            billing_order: c.billing_order,
        }
    }

    /// Build from an episode-aggregated cast row (show/season rollup). There is
    /// no join-row id — the person id stands in, and `character_name` carries
    /// the comma-joined distinct characters.
    pub fn from_aggregated(c: &AggregatedCast) -> Self {
        CastSummary {
            id: c.person_id.to_string(),
            person_id: c.person_id.to_string(),
            name: c.name.clone(),
            character_name: c.characters.clone(),
            headshot_url: c
                .headshot_url
                .clone()
                .map(|_| person_headshot_route(&c.person_id)),
            billing_order: None,
        }
    }
}

/// Lightweight crew reference for embedding in item responses.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CrewSummary {
    pub id: String,
    pub person_id: String,
    pub name: String,
    pub job: String,
    pub headshot_url: Option<String>,
}

impl CrewSummary {
    /// Build from a domain crew-with-person join row.
    pub fn from_crew_with_person(c: &CrewWithPerson) -> Self {
        CrewSummary {
            id: c.id.to_string(),
            person_id: c.person_id.to_string(),
            name: c.name.clone(),
            job: c.job.clone(),
            headshot_url: c
                .headshot_url
                .clone()
                .map(|_| person_headshot_route(&c.person_id)),
        }
    }

    /// Build from an episode-aggregated crew row (show/season rollup). The
    /// person id stands in for the missing join-row id.
    pub fn from_aggregated(c: &AggregatedCrew) -> Self {
        CrewSummary {
            id: c.person_id.to_string(),
            person_id: c.person_id.to_string(),
            name: c.name.clone(),
            job: c.job.clone(),
            headshot_url: c
                .headshot_url
                .clone()
                .map(|_| person_headshot_route(&c.person_id)),
        }
    }
}

/// A trailer/video link as exposed to the UI — enough to render a "watch
/// trailer" button (open the resolved URL) without leaking provider ids.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TrailerSummary {
    pub name: Option<String>,
    /// Resolved playable URL (YouTube/Vimeo).
    pub url: Option<String>,
    pub site: Option<String>,
    pub kind: Option<String>,
    /// True when the studio marked it official.
    pub is_official: bool,
}

impl TrailerSummary {
    /// Build from a domain trailer row.
    pub fn from_trailer(t: &Trailer) -> Self {
        TrailerSummary {
            name: t.name.clone(),
            url: t.url.clone(),
            site: t.site.clone(),
            kind: t.kind.clone(),
            is_official: t.is_official.unwrap_or(0) != 0,
        }
    }
}

/// A production company / studio as exposed to the UI.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CompanySummary {
    pub id: String,
    pub name: String,
    pub slug: Option<String>,
}

impl CompanySummary {
    /// Build from a domain company row.
    pub fn from_company(c: &Company) -> Self {
        CompanySummary {
            id: c.id.to_string(),
            name: c.name.clone(),
            slug: c.slug.clone(),
        }
    }
}

/// One artwork variant of an item — the art picker's grid.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ImageVariantResponse {
    pub id: String,
    /// "poster" | "backdrop" | "still" | …
    pub kind: String,
    /// Provider that sourced the variant ("tmdb" / "tvdb" / "nfo" / …).
    pub provider: String,
    /// Local route serving this exact variant through the image cache.
    pub url: String,
    /// Width in pixels, when the provider reports it.
    pub width: Option<i64>,
    /// Height in pixels, when the provider reports it.
    pub height: Option<i64>,
    /// Language of the artwork, if scoped.
    pub language: Option<String>,
    /// Provider artwork score (TVDb) — drives best-of-kind ordering.
    pub score: Option<f64>,
    /// Whether a cached copy is on disk right now.
    pub cached: bool,
    /// True when this variant is what the detail pages show for its kind
    /// (the provider's best-of-kind row; a user override makes none selected).
    pub selected: bool,
}

impl ImageVariantResponse {
    /// Build from a domain image row; `selected` is set by the route from the
    /// best-of-kind lookup (the row the proxy serves when no override exists).
    pub fn from_image(img: &MediaImage, item_id: &ItemId, selected: bool) -> Self {
        ImageVariantResponse {
            id: img.id.to_string(),
            kind: img.kind.clone(),
            provider: img.provider.clone(),
            url: format!("/api/v1/items/{}/images/variant/{}", item_id, img.id),
            width: img.width,
            height: img.height,
            language: img.language.clone(),
            score: img.score,
            cached: img.cached_at.is_some(),
            selected,
        }
    }
}

/// A library as exposed over the API — does not include internal-only fields.
#[derive(Debug, Serialize, ToSchema)]
pub struct LibraryResponse {
    pub id: String,
    pub name: String,
    pub r#type: String,
    /// Root folder on the server filesystem; `""` means unset (pre-1.0 rows).
    pub path: String,
    /// Unix seconds of the last completed scan; `null` = never scanned.
    pub last_scan_at: Option<i64>,
    /// `"idle"` or `"scanning"` — persisted so it survives SSE reconnects.
    pub scan_status: String,
    /// `"idle" | "running" | "done"` — background enrichment lifecycle,
    /// persisted so the admin cards converge without SSE (server authority).
    pub enrichment_status: String,
    /// Final counters of the last completed enrichment run (item-only).
    pub enrichment_done: i64,
    pub enrichment_total: i64,
    pub enrichment_failed: i64,
    /// Final episodes-written count of the last completed enrichment run — the
    /// real signal for show-first (TV) runs, whose item counters stay 0 (D7).
    pub enrichment_episodes_written: i64,
    /// `"idle" | "running" | "done"` — background probe lifecycle.
    pub probe_status: String,
    /// Final counters of the last completed probe run.
    pub probe_done: i64,
    pub probe_total: i64,
    pub probe_failed: i64,
    pub item_count: i64,
    /// Whether background trickplay sprite generation is enabled for this library.
    pub trickplay_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One library's "recently added" home row.
#[derive(Debug, Serialize, ToSchema)]
pub struct HomeLibraryRowResponse {
    /// The library this row belongs to (its name titles the row in the UI).
    pub library: LibraryResponse,
    /// The library's newest presentable entries (metadata + art), newest
    /// first. Empty rows are omitted from the response.
    #[schema(required)]
    pub recently_added: Vec<LibraryItemResponse>,
}

impl HomeLibraryRowResponse {
    /// Build a home row from the composed library DTO and its mapped entries.
    pub fn from_parts(library: LibraryResponse, recently_added: Vec<LibraryItemResponse>) -> Self {
        HomeLibraryRowResponse {
            library,
            recently_added,
        }
    }
}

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
    pub continue_watching: Vec<ItemResponse>,
    /// Up next — the episode to play next for shows the viewer has finished
    /// at least one episode of, most recently progressed show first. Each
    /// entry carries its show's title and season number so the card can label
    /// it; never artwork-filtered (user action), art chain resolved
    /// server-side. Empty when the viewer has finished nothing.
    #[schema(required)]
    pub up_next: Vec<ItemResponse>,
    /// The viewer's favorites, newest first, capped for the home rail. Never
    /// artwork-filtered (user action); the episode → season → show poster
    /// fallback is resolved server-side (`art_chain_resolved`).
    #[schema(required)]
    pub favorites: Vec<ItemResponse>,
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
        let artwork = &feed.artwork;
        let continue_watching: Vec<ItemResponse> = feed
            .continue_watching
            .iter()
            .filter_map(|item| {
                let state = feed.continue_states.get(&item.item.id)?;
                let mut response = ItemResponse::from_enriched(item)
                    .with_playback_position(state.position_seconds, state.duration_seconds)
                    .with_resolved_episode_art(artwork.continue_watching.get(&item.item.id));
                if let Some((show_title, season_number)) = feed.continue_context.get(&item.item.id)
                {
                    response = response.with_show_context(show_title, *season_number);
                }
                Some(response)
            })
            .collect();
        let up_next: Vec<ItemResponse> = feed
            .up_next
            .iter()
            .map(|entry| {
                ItemResponse::from_enriched(&entry.item)
                    .with_resolved_episode_art(artwork.up_next.get(&entry.item.item.id))
                    .with_show_context(&entry.show_title, entry.season_number)
            })
            .collect();
        let favorites: Vec<ItemResponse> = feed
            .favorites
            .iter()
            .map(|item| {
                ItemResponse::from_enriched(item)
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
            .map(LibraryItemResponse::from_entry)
            .collect();
        let recently_added: Vec<HomeLibraryRowResponse> = feed
            .rows
            .iter()
            .map(|row| {
                HomeLibraryRowResponse::from_parts(
                    LibraryResponse::from_library(&row.library.library, row.library.item_count),
                    row.recently_added
                        .iter()
                        .map(LibraryItemResponse::from_entry)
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

/// A media item with its effective metadata merged in.
#[derive(Debug, Serialize, ToSchema)]
pub struct ItemResponse {
    pub id: String,
    pub library_id: String,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub missing_since: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    // Effective metadata (merged from provider + overrides)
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

/// Paginated wrapper for item lists.
#[derive(Debug, Serialize, ToSchema)]
pub struct PaginatedItemsResponse {
    pub items: Vec<ItemResponse>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
    /// Opaque keyset cursor for the next page; `null` on the last page and on
    /// lists that page by offset only. Pass it back as `cursor`.
    pub next_cursor: Option<String>,
}

/// Paginated wrapper for show lists.
#[derive(Debug, Serialize, ToSchema)]
pub struct PaginatedShowsResponse {
    pub shows: Vec<ShowResponse>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
}

impl PaginatedShowsResponse {
    pub fn from_show_list(
        shows: &[mariner_core::TvShow],
        total: i64,
        offset: i64,
        limit: i64,
    ) -> Self {
        PaginatedShowsResponse {
            shows: shows.iter().map(ShowResponse::from_show).collect(),
            total,
            offset,
            limit,
        }
    }
}

/// A smart playlist as exposed over the API.
///
/// `rules` is the saved typed filter tree — the same recursive `FilterNode`
/// shape sent in the request — so the API is a faithful pass-through of the
/// saved-query contract.
#[derive(Debug, Serialize, ToSchema)]
pub struct SmartPlaylistResponse {
    pub id: String,
    pub name: String,
    /// The saved filter tree, or `null` for a match-everything playlist.
    #[schema(value_type = Value)]
    pub rules: Option<FilterNode>,
    /// Ordered sort tokens (`rating_desc,title_asc`); `null` means the engine
    /// default (title ascending).
    pub sorts: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A genre as exposed over the API — includes item count for UI badges and a
/// representative poster for the genre card.
#[derive(Debug, Serialize, ToSchema)]
pub struct GenreResponse {
    pub id: String,
    pub name: String,
    pub item_count: i64,
    pub image_url: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A person as exposed over the API — includes credit count for UI badges.
#[derive(Debug, Serialize, ToSchema)]
pub struct PersonResponse {
    pub id: String,
    pub name: String,
    pub provider_id: Option<String>,
    pub headshot_url: Option<String>,
    pub credit_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl SmartPlaylistResponse {
    /// Build a `SmartPlaylistResponse` from a domain smart playlist.
    pub fn from_playlist(playlist: &SmartPlaylist) -> Self {
        SmartPlaylistResponse {
            id: playlist.id.to_string(),
            name: playlist.name.clone(),
            // The row is decoded to a typed `FilterNode` at the DB boundary,
            // so the response serializes it without re-parsing stored JSON.
            rules: playlist.rules.0.clone(),
            sorts: playlist.sorts.as_ref().map(ToString::to_string),
            created_at: playlist.created_at,
            updated_at: playlist.updated_at,
        }
    }
}

impl GenreResponse {
    /// Build a `GenreResponse` from a domain genre, its tagged-item count, and
    /// the representative entry its card borrows artwork from.
    pub fn from_genre(genre: &Genre, item_count: i64, artwork: Option<&GenreArtwork>) -> Self {
        GenreResponse {
            id: genre.id.to_string(),
            name: genre.name.clone(),
            item_count,
            image_url: artwork.map(|art| match art {
                GenreArtwork::Show(show_id) => {
                    format!("/api/v1/shows/{show_id}/images/poster")
                }
                GenreArtwork::Item(item_id) => {
                    format!("/api/v1/items/{item_id}/images/poster")
                }
            }),
            created_at: genre.created_at,
            updated_at: genre.updated_at,
        }
    }
}

impl PersonResponse {
    /// Build a `PersonResponse` from a domain person and their credit count.
    pub fn from_person(person: &Person, credit_count: i64) -> Self {
        PersonResponse {
            id: person.id.to_string(),
            name: person.name.clone(),
            provider_id: person.provider_id.clone(),
            headshot_url: person
                .headshot_url
                .clone()
                .map(|_| person_headshot_route(&person.id)),
            credit_count,
            created_at: person.created_at,
            updated_at: person.updated_at,
        }
    }
}

/// A paginated people list — the people page's browse surface.
#[derive(Debug, Serialize, ToSchema)]
pub struct PaginatedPeopleResponse {
    /// The people on this page, ordered by credit count (descending), then name.
    #[schema(required)]
    pub people: Vec<PersonResponse>,
    /// Total number of people across all pages.
    #[schema(required)]
    pub total: i64,
    /// Number of people skipped.
    #[schema(required)]
    pub offset: i64,
    /// Maximum people on this page.
    #[schema(required)]
    pub limit: i64,
}

impl PaginatedPeopleResponse {
    /// Build a paginated people response from service-level results.
    pub fn from_result(people: Vec<PersonResponse>, total: i64, offset: i64, limit: i64) -> Self {
        PaginatedPeopleResponse {
            people,
            total,
            offset,
            limit,
        }
    }
}

impl LibraryResponse {
    /// Build a `LibraryResponse` from a domain library and its item count.
    ///
    /// Centralises the domain-to-DTO mapping so handlers don't repeat the
    /// field-by-field assignment.
    pub fn from_library(lib: &Library, item_count: i64) -> Self {
        LibraryResponse {
            id: lib.id.to_string(),
            name: lib.name.clone(),
            r#type: lib.r#type.as_str().to_owned(),
            path: lib.path.clone(),
            last_scan_at: lib.last_scan_at,
            scan_status: lib.scan_status.as_str().to_owned(),
            enrichment_status: lib.enrichment_status.as_str().to_owned(),
            enrichment_done: lib.enrichment_done,
            enrichment_total: lib.enrichment_total,
            enrichment_failed: lib.enrichment_failed,
            enrichment_episodes_written: lib.enrichment_episodes_written,
            probe_status: lib.probe_status.as_str().to_owned(),
            probe_done: lib.probe_done,
            probe_total: lib.probe_total,
            probe_failed: lib.probe_failed,
            item_count,
            trickplay_enabled: lib.trickplay_enabled,
            created_at: lib.created_at,
            updated_at: lib.updated_at,
        }
    }
}

/// A media folder found on the server filesystem during setup.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DetectedFolderResponse {
    /// Absolute path of the folder.
    pub path: String,
    /// Guessed library type (`movie`/`tv`/`music`/`other`).
    pub r#type: String,
    /// Sum of sizes of files matching the type's extensions (bytes).
    pub size_bytes: i64,
    /// Number of files matching the type's extensions (capped).
    pub item_count: i64,
}

impl DetectedFolderResponse {
    /// Build a `DetectedFolderResponse` from a core `DetectedFolder`.
    pub fn from_detected(folder: &DetectedFolder) -> Self {
        DetectedFolderResponse {
            path: folder.path.clone(),
            r#type: folder.r#type.as_str().to_owned(),
            size_bytes: folder.size_bytes,
            item_count: folder.item_count,
        }
    }
}

/// Response body for `POST /libraries/{id}/scan`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ScanAcceptedResponse {
    /// The library whose scan pipeline was started.
    pub library_id: String,
}

impl ScanAcceptedResponse {
    /// Build the accepted-scan DTO from the parsed library id.
    pub fn new(library_id: String) -> Self {
        ScanAcceptedResponse { library_id }
    }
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
            // Up-next-only context; every other surface leaves it null (the
            // same list-specific-field precedent as position_seconds).
            show_title: None,
            season_number: None,
            album_id: item.album_id.as_ref().map(|a| a.to_string()),
            track_number: item.track_number,
            created_at: item.created_at,
            updated_at: item.updated_at,
            // The empty title is the canonical "unnamed" marker for episodes
            // whose provider omitted a name — surface it as null so the client
            // renders its own localized fallback from `episode_number`.
            title: meta.and_then(|m| (!m.title.is_empty()).then(|| m.title.clone())),
            year: meta.and_then(|m| m.year),
            runtime: meta.and_then(|m| m.runtime),
            overview: meta.and_then(|m| m.overview.clone()),
            // Artwork is served through the local image cache: the
            // route serves cached bytes, fills itself on miss, and chains to
            // the origin URL when there is nothing cached. Presence here means
            // "art exists", not "this is the origin URL".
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
            // Nothing up the chain carries art — poster_url stays null and the
            // client renders the missing-art placeholder without any lookup.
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
        ItemResponse::from_item(&enriched.item, enriched.metadata.as_ref())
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
                    .map(CastSummary::from_cast_with_person)
                    .collect(),
            )
            .with_crew(
                enriched
                    .crew
                    .iter()
                    .map(CrewSummary::from_crew_with_person)
                    .collect(),
            )
            .with_favorited(enriched.favorited)
    }
}

impl PaginatedItemsResponse {
    /// Build a paginated response from a service-level paginated result.
    pub fn from_result(result: PaginatedItemsResult) -> Self {
        PaginatedItemsResponse {
            items: result
                .items
                .iter()
                .map(ItemResponse::from_enriched)
                .collect(),
            total: result.total,
            offset: result.offset,
            limit: result.limit,
            next_cursor: result.next_cursor,
        }
    }
}

/// A structured, type-tagged library entry — the only shape browse/listing
/// surfaces return. A TV entry carries its full show → seasons → episodes
/// subtree, so a show's episodes never spill into a flat item list.
#[derive(Debug, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LibraryItemResponse {
    #[schema(title = "MovieLibraryItem")]
    Movie {
        #[schema(required)]
        item: ItemResponse,
    },
    #[schema(title = "MusicLibraryItem")]
    Music {
        #[schema(required)]
        item: ItemResponse,
    },
    #[schema(title = "TvLibraryItem")]
    Tv {
        #[schema(required)]
        show: ShowResponse,
        #[schema(required)]
        seasons: Vec<TvSeasonEntryResponse>,
    },
}

/// One season inside a TV library entry, with its episodes.
#[derive(Debug, Serialize, ToSchema)]
pub struct TvSeasonEntryResponse {
    #[schema(required)]
    pub season: SeasonResponse,
    #[schema(required)]
    pub episodes: Vec<ItemResponse>,
}

impl TvSeasonEntryResponse {
    /// Build from a service-level season entry.
    pub fn from_entry(entry: &TvSeasonEntry) -> Self {
        TvSeasonEntryResponse {
            season: SeasonResponse::from_season(&entry.season),
            episodes: entry
                .episodes
                .iter()
                .map(ItemResponse::from_enriched)
                .collect(),
        }
    }
}

impl LibraryItemResponse {
    /// Build a typed library entry from a service-level entry.
    pub fn from_entry(entry: &LibraryItem) -> Self {
        match entry {
            LibraryItem::Movie(item) => LibraryItemResponse::Movie {
                item: ItemResponse::from_enriched(item),
            },
            LibraryItem::Music(item) => LibraryItemResponse::Music {
                item: ItemResponse::from_enriched(item),
            },
            LibraryItem::Tv(TvShowEntry { show, seasons }) => LibraryItemResponse::Tv {
                show: ShowResponse::from_show(show),
                seasons: seasons
                    .iter()
                    .map(TvSeasonEntryResponse::from_entry)
                    .collect(),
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
        PaginatedLibraryItemsResponse {
            items: result
                .items
                .iter()
                .map(LibraryItemResponse::from_entry)
                .collect(),
            total: result.total,
            offset: result.offset,
            limit: result.limit,
            next_cursor: result.next_cursor,
        }
    }
}

/// Search response: structured library entries plus a capped people list.
#[derive(Debug, Serialize, ToSchema)]
pub struct SearchResponse {
    /// Structured entries (movie | music | tv-with-seasons) matching by title
    /// or cast/crew name — paginated.
    #[schema(required)]
    pub items: Vec<LibraryItemResponse>,
    /// People whose name matches the query — capped, not paginated.
    #[schema(required)]
    pub people: Vec<PersonResponse>,
    /// Total number of matching entries (for pagination).
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
    /// A "did you mean" correction when the raw query matched nothing (single
    /// token typos only); the `items`/`people` above are already the corrected
    /// results, so the client can render the suggestion as a one-tap retry.
    pub suggestion: Option<String>,
}

impl SearchResponse {
    /// Build a search response from service-level results.
    pub fn from_result(result: SearchResult) -> Self {
        let items: Vec<LibraryItemResponse> = result
            .entries
            .items
            .iter()
            .map(LibraryItemResponse::from_entry)
            .collect();
        SearchResponse {
            items,
            people: result
                .people
                .iter()
                .map(|p| PersonResponse::from_person(&p.person, p.credit_count))
                .collect(),
            total: result.entries.total,
            offset: result.entries.offset,
            limit: result.entries.limit,
            suggestion: result.suggestion,
        }
    }
}

/// A user-owned collection as exposed over the API — includes item count for
/// UI badges.
#[derive(Debug, Serialize, ToSchema)]
pub struct CollectionResponse {
    pub id: String,
    pub name: String,
    pub item_count: i64,
    /// Whether the list request's `contains_item_id`/`contains_show_id` target
    /// is a member of this collection — `None` when no membership probe ran.
    pub contains_target: Option<bool>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl CollectionResponse {
    /// Build a `CollectionResponse` from a domain collection and its item count.
    pub fn from_collection(collection: &Collection, item_count: i64) -> Self {
        CollectionResponse {
            id: collection.id.to_string(),
            name: collection.name.clone(),
            item_count,
            contains_target: None,
            created_at: collection.created_at,
            updated_at: collection.updated_at,
        }
    }

    /// Build a response from a service-level collection-with-count (carries
    /// the membership-probe flag).
    pub fn from_collection_with_count(c: &CollectionWithCount) -> Self {
        CollectionResponse {
            id: c.collection.id.to_string(),
            name: c.collection.name.clone(),
            item_count: c.item_count,
            contains_target: c.contains_target,
            created_at: c.collection.created_at,
            updated_at: c.collection.updated_at,
        }
    }
}

/// A TV show as exposed over the API — includes episode count for UI badges.
#[derive(Debug, Serialize, ToSchema)]
pub struct ShowResponse {
    pub id: String,
    pub library_id: String,
    pub title: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    /// True when any present episode still needs human review.
    pub needs_review: bool,
    pub poster_url: Option<String>,
    /// Landscape artwork — the poster stays the universal fallback.
    pub backdrop_url: Option<String>,
    pub overview: Option<String>,
    pub year: Option<i64>,
    pub content_rating: Option<String>,
    /// Broadcast status ("Ended", "Returning Series", …).
    pub status: Option<String>,
    /// Original language (BCP 47-ish code, e.g. "en").
    pub original_language: Option<String>,
    /// Country of origin.
    pub original_country: Option<String>,
    /// First broadcast network.
    pub original_network: Option<String>,
    /// Provider popularity/score signal.
    pub score: Option<f64>,
    /// Normalized Mariner quality score (0–100) aggregated across all sources.
    pub mariner_score: Option<f64>,
    /// Normalized Mariner attention score (0–100) aggregated across all sources.
    pub mariner_popularity: Option<f64>,
    /// First air date (unix seconds).
    pub first_aired: Option<i64>,
    /// Last air date (unix seconds).
    pub last_aired: Option<i64>,
    /// Next air date (unix seconds).
    pub next_aired: Option<i64>,
    /// Average episode runtime in minutes.
    pub average_runtime: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A TV season as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct SeasonResponse {
    pub id: String,
    pub show_id: String,
    pub season_number: i64,
    pub provider_id: Option<String>,
    /// True when any present episode still needs human review.
    pub needs_review: bool,
    pub poster_url: Option<String>,
    /// Landscape artwork — usually inherits the show's backdrop in the UI.
    pub backdrop_url: Option<String>,
    pub overview: Option<String>,
    pub name: Option<String>,
    /// Release year of the season, when known.
    pub year: Option<i64>,
    /// Season premiere date (unix seconds).
    pub air_date: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A show with its seasons attached — the show-detail response. `cast`/`crew`
/// are aggregated across every episode (deduped by person; crew by person+job)
/// — a read-only rollup of the episode credits, no show-level cast tables.
#[derive(Debug, Serialize, ToSchema)]
pub struct ShowDetailResponse {
    pub show: ShowResponse,
    #[schema(required)]
    pub seasons: Vec<SeasonResponse>,
    /// Cast across all episodes, ordered by episode-appearance count.
    #[schema(required)]
    pub cast: Vec<CastSummary>,
    /// Crew across all episodes, ordered by episode-appearance count.
    #[schema(required)]
    pub crew: Vec<CrewSummary>,
    /// Show-level trailers.
    #[schema(required)]
    pub trailers: Vec<TrailerSummary>,
    /// Companies aggregated from the show's episodes (distinct).
    #[schema(required)]
    pub companies: Vec<CompanySummary>,
    /// Genres aggregated from the show's episodes (distinct).
    #[schema(required)]
    pub genres: Vec<GenreSummary>,
}

/// Lightweight show reference for embedding in season detail.
#[derive(Debug, Serialize, ToSchema)]
pub struct ShowSummary {
    pub id: String,
    pub title: String,
}

/// A season with its parent show attached — the season-detail response.
/// `cast`/`crew` are the season's episode rollup (same aggregation as the
/// show-detail response, scoped to this season's episodes).
#[derive(Debug, Serialize, ToSchema)]
pub struct SeasonDetailResponse {
    pub season: SeasonResponse,
    pub show: ShowSummary,
    /// Cast across the season's episodes, ordered by episode-appearance count.
    #[schema(required)]
    pub cast: Vec<CastSummary>,
    /// Crew across the season's episodes, ordered by episode-appearance count.
    #[schema(required)]
    pub crew: Vec<CrewSummary>,
    /// Season-level trailers.
    #[schema(required)]
    pub trailers: Vec<TrailerSummary>,
    /// Genres aggregated from the season's episodes (distinct).
    #[schema(required)]
    pub genres: Vec<GenreSummary>,
}

impl ShowResponse {
    /// Build a `ShowResponse` from a domain show.
    pub fn from_show(show: &TvShow) -> Self {
        ShowResponse {
            id: show.id.to_string(),
            library_id: show.library_id.to_string(),
            title: show.title.clone(),
            provider_id: show.provider_id.clone(),
            provider: show.provider.clone(),
            needs_review: false,
            // Artwork is served through the local image cache; see
            // `ItemResponse::from_item` for the route contract.
            poster_url: show
                .poster_url
                .clone()
                .map(|_| format!("/api/v1/shows/{}/images/poster", show.id)),
            backdrop_url: show
                .backdrop_url
                .clone()
                .map(|_| format!("/api/v1/shows/{}/images/backdrop", show.id)),
            overview: show.overview.clone(),
            year: show.year,
            content_rating: show.content_rating.clone(),
            status: show.status.clone(),
            original_language: show.original_language.clone(),
            original_country: show.original_country.clone(),
            original_network: show.original_network.clone(),
            score: show.score,
            mariner_score: show.mariner_score,
            mariner_popularity: show.mariner_popularity,
            first_aired: show.first_aired,
            last_aired: show.last_aired,
            next_aired: show.next_aired,
            average_runtime: show.average_runtime,
            created_at: show.created_at,
            updated_at: show.updated_at,
        }
    }

    /// Set the show's best-effort-review flag.
    pub fn with_needs_review(mut self, needs_review: bool) -> Self {
        self.needs_review = needs_review;
        self
    }
}

impl SeasonResponse {
    /// Build a `SeasonResponse` from a domain season.
    pub fn from_season(season: &TvSeason) -> Self {
        SeasonResponse {
            id: season.id.to_string(),
            show_id: season.show_id.to_string(),
            season_number: season.season_number,
            provider_id: season.provider_id.clone(),
            needs_review: false,
            // Artwork is served through the local image cache; see
            // `ItemResponse::from_item` for the route contract.
            poster_url: season
                .poster_url
                .clone()
                .map(|_| format!("/api/v1/seasons/{}/images/poster", season.id)),
            backdrop_url: season
                .backdrop_url
                .clone()
                .map(|_| format!("/api/v1/seasons/{}/images/backdrop", season.id)),
            overview: season.overview.clone(),
            name: season.name.clone(),
            year: season.year,
            air_date: season.air_date,
            created_at: season.created_at,
            updated_at: season.updated_at,
        }
    }

    /// Set the season's best-effort-review flag.
    pub fn with_needs_review(mut self, needs_review: bool) -> Self {
        self.needs_review = needs_review;
        self
    }
}

impl ShowDetailResponse {
    /// Build a `ShowDetailResponse` from a service-level show detail (show +
    /// seasons + the aggregated cast/crew rollup + trailers + companies).
    pub fn from_detail(detail: &mariner_core::services::ShowDetail) -> Self {
        ShowDetailResponse {
            show: ShowResponse::from_show(&detail.show).with_needs_review(detail.needs_review),
            seasons: detail
                .seasons
                .iter()
                .map(SeasonResponse::from_season)
                .collect(),
            cast: detail
                .cast
                .iter()
                .map(CastSummary::from_aggregated)
                .collect(),
            crew: detail
                .crew
                .iter()
                .map(CrewSummary::from_aggregated)
                .collect(),
            trailers: detail
                .trailers
                .iter()
                .map(TrailerSummary::from_trailer)
                .collect(),
            companies: detail
                .companies
                .iter()
                .map(CompanySummary::from_company)
                .collect(),
            genres: detail.genres.iter().map(GenreSummary::from_genre).collect(),
        }
    }
}

impl SeasonDetailResponse {
    /// Build a `SeasonDetailResponse` from a service-level season detail
    /// (season + parent show + the season's aggregated cast/crew rollup +
    /// trailers + genres).
    pub fn from_season_detail(detail: &mariner_core::services::SeasonDetail) -> Self {
        SeasonDetailResponse {
            season: SeasonResponse::from_season(&detail.season)
                .with_needs_review(detail.needs_review),
            show: ShowSummary {
                id: detail.show.id.to_string(),
                title: detail.show.title.clone(),
            },
            cast: detail
                .cast
                .iter()
                .map(CastSummary::from_aggregated)
                .collect(),
            crew: detail
                .crew
                .iter()
                .map(CrewSummary::from_aggregated)
                .collect(),
            trailers: detail
                .trailers
                .iter()
                .map(TrailerSummary::from_trailer)
                .collect(),
            genres: detail.genres.iter().map(GenreSummary::from_genre).collect(),
        }
    }
}

/// A music artist as exposed over the API — includes album count for UI badges.
#[derive(Debug, Serialize, ToSchema)]
pub struct ArtistResponse {
    pub id: String,
    pub name: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub album_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A music album as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlbumResponse {
    pub id: String,
    pub artist_id: String,
    pub title: String,
    pub year: Option<i64>,
    pub provider_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Lightweight artist reference for embedding in album detail.
#[derive(Debug, Serialize, ToSchema)]
pub struct ArtistSummary {
    pub id: String,
    pub name: String,
}

/// An artist with their albums attached — the artist-detail response.
#[derive(Debug, Serialize, ToSchema)]
pub struct ArtistDetailResponse {
    pub artist: ArtistResponse,
    #[schema(required)]
    pub albums: Vec<AlbumResponse>,
}

/// An album with its artist attached — the album-detail response.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlbumDetailResponse {
    pub album: AlbumResponse,
    pub artist: ArtistSummary,
}

impl ArtistResponse {
    /// Build an `ArtistResponse` from a domain artist and its album count.
    pub fn from_artist(artist: &Artist, album_count: i64) -> Self {
        ArtistResponse {
            id: artist.id.to_string(),
            name: artist.name.clone(),
            provider_id: artist.provider_id.clone(),
            provider: artist.provider.clone(),
            album_count,
            created_at: artist.created_at,
            updated_at: artist.updated_at,
        }
    }
}

impl AlbumResponse {
    /// Build an `AlbumResponse` from a domain album.
    pub fn from_album(album: &Album) -> Self {
        AlbumResponse {
            id: album.id.to_string(),
            artist_id: album.artist_id.to_string(),
            title: album.title.clone(),
            year: album.year,
            provider_id: album.provider_id.clone(),
            created_at: album.created_at,
            updated_at: album.updated_at,
        }
    }
}

impl ArtistDetailResponse {
    /// Build an `ArtistDetailResponse` from a domain artist and their albums.
    pub fn from_artist_and_albums(artist: &Artist, album_count: i64, albums: &[Album]) -> Self {
        ArtistDetailResponse {
            artist: ArtistResponse::from_artist(artist, album_count),
            albums: albums.iter().map(AlbumResponse::from_album).collect(),
        }
    }
}

impl AlbumDetailResponse {
    /// Build an `AlbumDetailResponse` from a domain album and its artist.
    pub fn from_album_and_artist(album: &Album, artist: &Artist) -> Self {
        AlbumDetailResponse {
            album: AlbumResponse::from_album(album),
            artist: ArtistSummary {
                id: artist.id.to_string(),
                name: artist.name.clone(),
            },
        }
    }
}

/// One manual metadata override as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct OverrideResponse {
    pub field_name: String,
    pub override_value: String,
    pub updated_at: i64,
}

/// The raw provider metadata row as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProviderMetadataResponse {
    pub id: String,
    pub media_item_id: String,
    pub title: String,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    pub content_rating: Option<String>,
    pub needs_review: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The metadata-override view of one item: raw provider row + override rows.
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataDetailResponse {
    /// The raw provider row (`null` when the item has not been enriched).
    pub provider: Option<ProviderMetadataResponse>,
    #[schema(required)]
    pub overrides: Vec<OverrideResponse>,
}

impl OverrideResponse {
    /// Build an `OverrideResponse` from a domain override row.
    pub fn from_override(override_row: &MetadataOverride) -> Self {
        OverrideResponse {
            field_name: override_row.field_name.clone(),
            override_value: override_row.override_value.clone(),
            updated_at: override_row.updated_at,
        }
    }
}

impl ProviderMetadataResponse {
    /// Build a `ProviderMetadataResponse` from a domain metadata row.
    pub fn from_metadata(metadata: &MediaMetadata) -> Self {
        ProviderMetadataResponse {
            id: metadata.id.to_string(),
            media_item_id: metadata.media_item_id.to_string(),
            title: metadata.title.clone(),
            year: metadata.year,
            runtime: metadata.runtime,
            overview: metadata.overview.clone(),
            poster_url: metadata.poster_url.clone(),
            provider_id: metadata.provider_id.clone(),
            provider: metadata.provider.clone(),
            release_date: metadata.release_date.clone(),
            vote_average: metadata.vote_average,
            vote_count: metadata.vote_count,
            content_rating: metadata.content_rating.clone(),
            needs_review: metadata.needs_review,
            created_at: metadata.created_at,
            updated_at: metadata.updated_at,
        }
    }
}

impl MetadataDetailResponse {
    /// Build a `MetadataDetailResponse` from a service-level override detail.
    pub fn from_detail(detail: &mariner_core::services::OverrideDetail) -> Self {
        MetadataDetailResponse {
            provider: detail
                .provider
                .as_ref()
                .map(ProviderMetadataResponse::from_metadata),
            overrides: detail
                .overrides
                .iter()
                .map(OverrideResponse::from_override)
                .collect(),
        }
    }
}

/// Body for `PUT /items/{id}/markers` — manual intro/credits override.
/// Per kind: `{...}` sets the manual marker, `null` clears it (restoring the
/// automatic embedded/detection markers), absent leaves it untouched. The
/// outer `Option` is the presence tri-state: `None` = the key was absent
/// (leave), `Some(None)` = explicit `null` (clear), `Some(Some(t))` = set — a
/// single-kind request must never touch the other kind's manual layer (H5).
#[derive(Debug, ToSchema)]
pub struct UpdateMarkersRequest {
    /// `null` clears the manual intro; absent leaves it untouched.
    pub intro: Option<Option<MarkerTimesDto>>,
    /// `null` clears the manual credits; absent leaves them untouched.
    pub credits: Option<Option<MarkerTimesDto>>,
}

impl<'de> Deserialize<'de> for UpdateMarkersRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Raw {
            #[serde(default, deserialize_with = "deserialize_some")]
            intro: Option<Option<MarkerTimesDto>>,
            #[serde(default, deserialize_with = "deserialize_some")]
            credits: Option<Option<MarkerTimesDto>>,
        }
        let raw = Raw::deserialize(deserializer)?;
        Ok(UpdateMarkersRequest {
            intro: raw.intro,
            credits: raw.credits,
        })
    }
}

/// `deserialize_with` helper: turns the field into `Option<T>` where `None`
/// means "the key was absent" (serde's `default`) — so the inner `Option`
/// can carry the explicit `null`/value distinction (H5 tri-state).
fn deserialize_some<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

/// One failed (show, season) analysis for the markers-status response — the
/// admin's list of what needs investigation (plan B.3.3, D-7).
#[derive(Debug, Serialize, ToSchema)]
pub struct FailedMarkerAnalysisDto {
    pub show_id: String,
    pub season_id: String,
    pub show_name: Option<String>,
    pub season_number: Option<i64>,
    pub episode_count: i64,
    pub attempt_count: i64,
    pub last_error: Option<String>,
    pub analyzed_at: Option<i64>,
}

impl FailedMarkerAnalysisDto {
    pub fn from_row(r: &mariner_core::FailedAnalysisRow) -> Self {
        Self {
            show_id: r.show_id.to_string(),
            season_id: r.season_id.to_string(),
            show_name: r.show_name.clone(),
            season_number: r.season_number,
            episode_count: r.episode_count,
            attempt_count: r.attempt_count,
            last_error: r.last_error.clone(),
            analyzed_at: r.analyzed_at,
        }
    }
}

/// Body for the manual marker-analysis sweep trigger (admin action, plan B.3.3).
#[derive(Debug, Deserialize, ToSchema)]
pub struct AnalyzeMarkersRequest {
    /// Restrict the pass to one library; absent/null = every library.
    #[serde(default)]
    pub library_id: Option<String>,
    /// Reset the retry gate of failed seasons and force re-analysis — the
    /// only way to auto-re-try past the hard ceiling (D-7).
    #[serde(default)]
    pub force_failed: bool,
}

/// Result of an admin marker-analysis sweep (plan B.3.3).
#[derive(Debug, Serialize, ToSchema)]
pub struct AnalyzeMarkersResponse {
    /// Library the pass was scoped to; null = every library.
    pub library_id: Option<String>,
    /// Candidate seasons (probed ≥ min_episodes) — the pass's target set.
    pub total_pending: usize,
    /// Tasks accepted by the worker pool.
    pub enqueued: usize,
    /// Tasks dropped because the pool was saturated — run the pass again later.
    pub dropped: usize,
}

impl AnalyzeMarkersResponse {
    pub fn from_sweep(library_id: Option<String>, candidates: usize, enqueued: usize) -> Self {
        Self {
            library_id,
            total_pending: candidates,
            enqueued,
            dropped: candidates.saturating_sub(enqueued),
        }
    }
}

/// A missing-metadata health entry — a media item path or a TV show label.
/// These have no resolved richer title, so the `title` carries the display
/// label (the file path for items, the show title for shows).
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataHealthItemResponse {
    pub id: String,
    /// Display label — the file path for media items, the show title for shows.
    pub title: String,
    /// Full library path of the media item, original file name included — the
    /// reliable identity when the matched title is wrong. `null` for TV shows,
    /// which have no single file.
    pub path: Option<String>,
    /// The item's media type — `"movie"` or `"music"` (a track has an album).
    /// Lets the manual-resolve dialog preselect the right default provider.
    pub media_type: String,
    /// Why a TV show is in its bucket — e.g. "missing poster",
    /// "3 episodes without metadata", "2 episodes flagged for review".
    /// `null` for media items (their bucket implies the reason).
    pub reason: Option<String>,
    /// Which needs-review bucket an item row came from — `needs_review` |
    /// `fallback` | `missing`. `null` for TV shows and for the legacy
    /// aggregate health buckets (there the section implies the bucket).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bucket: Option<String>,
}

impl MetadataHealthItemResponse {
    /// Media item — the display label is the resolved metadata title when
    /// present, else the file path (missing-metadata items have no title).
    pub fn from_missing_item(i: &mariner_core::HealthItem) -> Self {
        Self::from_item_with_bucket(i, None)
    }

    /// Media item from the unified needs-review list — carries its bucket
    /// (`needs_review` | `fallback` | `missing`) for the row badge.
    pub fn from_item_with_bucket(i: &mariner_core::HealthItem, bucket: Option<&str>) -> Self {
        MetadataHealthItemResponse {
            id: i.id.to_string(),
            title: i.title.clone().unwrap_or_else(|| i.path.clone()),
            path: Some(i.path.clone()),
            media_type: if i.is_track { "music" } else { "movie" }.to_owned(),
            reason: None,
            bucket: bucket.map(str::to_owned),
        }
    }

    /// Show missing metadata — the show title, plus why it's flagged.
    pub fn from_missing_show(s: &mariner_core::ShowHealthItem) -> Self {
        MetadataHealthItemResponse {
            id: s.id.to_string(),
            title: s.title.clone(),
            path: None,
            media_type: "tv".to_owned(),
            reason: (!s.reason.is_empty()).then(|| s.reason.clone()),
            bucket: None,
        }
    }
}

/// A missing-metadata subgroup (media items / TV shows), with its true total
/// and a capped list of members.
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataHealthGroupResponse {
    pub count: i64,
    pub items: Vec<MetadataHealthItemResponse>,
}

/// The health report's missing-metadata section — media items and TV shows
/// that have not been enriched yet. TV seasons/episodes are not surfaced
/// separately: a show's incomplete seasons and episodes roll up into the
/// show-level "missing enrichment" entry, so the admin manages TV enrichment
/// at the show level.
#[derive(Debug, Serialize, ToSchema)]
pub struct MissingMetadataResponse {
    /// Media items (movies + tracks; non-TV) with no provider-metadata row.
    pub items: MetadataHealthGroupResponse,
    /// TV shows missing enrichment (no show metadata, an incomplete season, or
    /// an incomplete episode).
    pub shows: MetadataHealthGroupResponse,
}

impl MetadataHealthGroupResponse {
    /// Build a missing-metadata subgroup from its true total + mapped rows.
    pub fn new(count: i64, items: Vec<MetadataHealthItemResponse>) -> Self {
        MetadataHealthGroupResponse { count, items }
    }
}

impl MissingMetadataResponse {
    /// Assemble the missing-metadata subgroups (media items / TV shows).
    pub fn new(items: MetadataHealthGroupResponse, shows: MetadataHealthGroupResponse) -> Self {
        MissingMetadataResponse { items, shows }
    }
}

/// A generic health-bucket split into non-TV media items and whole TV shows.
/// Used for the needs-review and fallback buckets: episodes roll up into their
/// show (via EXISTS on the episode metadata), so the admin reviews/fixes the
/// whole show once rather than every episode row. Structurally identical to
/// [`MissingMetadataResponse`] (`items` + `shows`).
#[derive(Debug, Serialize, ToSchema)]
pub struct BucketSplitResponse {
    /// Non-TV media items (movies + tracks) in the bucket.
    pub items: MetadataHealthGroupResponse,
    /// Whole TV shows in the bucket (episodes rolled up).
    pub shows: MetadataHealthGroupResponse,
}

impl BucketSplitResponse {
    /// Assemble a split bucket from its media-items and TV-shows subgroups.
    pub fn new(items: MetadataHealthGroupResponse, shows: MetadataHealthGroupResponse) -> Self {
        BucketSplitResponse { items, shows }
    }
}
