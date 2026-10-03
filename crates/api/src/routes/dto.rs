//! Shared response DTOs for library and item endpoints.
//!
//! These are distinct from internal domain structs so that future schema
//! changes to the database or domain model don't become API-breaking changes.

use mariner_core::domain::PersonId;
use mariner_core::models::album::Album;
use mariner_core::models::artist::Artist;
use mariner_core::models::collection::Collection;
use mariner_core::models::library::Library;
use mariner_core::models::media_image::MediaImage;
use mariner_core::models::media_metadata::MediaMetadata;
use mariner_core::models::metadata_override::{EffectiveMetadata, MetadataOverride};
use mariner_core::models::person::{
    AggregatedCast, AggregatedCrew, CastWithPerson, CrewWithPerson,
};
use mariner_core::models::playback_state::PlaybackState;
use mariner_core::models::share_token::ShareToken;
use mariner_core::models::subtitle::Subtitle;
use mariner_core::models::technical_info::{MediaAudioTrack, MediaSubtitleTrack};
use mariner_core::models::trailer::Trailer;
use mariner_core::models::tv_season::TvSeason;
use mariner_core::models::tv_show::TvShow;
use mariner_core::models::MediaItem;
use mariner_core::models::Person;
use mariner_core::models::SmartPlaylist;
use mariner_core::models::{Company, Genre, GenreArtwork};
use mariner_core::services::collection::CollectionWithCount;
use mariner_core::services::{
    DetectedFolder, EnrichedItem, EpisodeArtSource, HlsSessionInfo, HomeFeed, LibraryItem,
    PaginatedItemsResult, PaginatedLibraryResult, SearchResult, TechnicalInfoDetail,
    TrickplayGenerateReport, TvSeasonEntry, TvShowEntry,
};
use mariner_core::services::{
    PartyChatKind, PartyChatMessage, PartyState, PartySummary, PartyTransportView, PartyView,
};
use mariner_core::ItemId;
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

/// One artwork variant of an item — the art picker's grid (ADR-068 Phase 5).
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
                Some(
                    ItemResponse::from_enriched(item)
                        .with_playback_position(state.position_seconds, state.duration_seconds)
                        .with_resolved_episode_art(artwork.continue_watching.get(&item.item.id)),
                )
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
        shows: &[mariner_core::models::tv_show::TvShow],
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
/// `rules` is the stored JSON verbatim — the same recursive `FilterNode`
/// shape sent in the request — so the API is a faithful pass-through of the
/// saved-query contract.
#[derive(Debug, Serialize, ToSchema)]
pub struct SmartPlaylistResponse {
    pub id: String,
    pub name: String,
    /// The saved filter tree, or `null` for a match-everything playlist.
    pub rules: serde_json::Value,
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

/// Simple health-check body response.
///
/// Used by monitoring tools and load balancers to verify the service is
/// running.
#[derive(Debug, Serialize, ToSchema)]
pub struct HealthResponse {
    /// Always "ok" when the server is healthy.
    pub status: String,
}

impl HealthResponse {
    /// Create a healthy response.
    pub fn healthy() -> Self {
        HealthResponse {
            status: "ok".to_owned(),
        }
    }
}

/// A viewer profile as exposed via the API.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ProfileResponse {
    pub id: String,
    pub display_name: String,
    /// "standard" | "kid" | "grandparent".
    pub kind: String,
    /// Built-in avatar key; null renders initials.
    pub avatar_key: Option<String>,
    /// Admin-set content ceiling; null = unrestricted. Read-only for the
    /// profile owner.
    pub max_content_rating: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl ProfileResponse {
    /// Build from a domain profile.
    pub fn from_profile(profile: &mariner_core::models::Profile) -> Self {
        ProfileResponse {
            id: profile.id.to_string(),
            display_name: profile.display_name.clone(),
            kind: profile.kind.as_str().to_owned(),
            avatar_key: profile.avatar_key.clone(),
            max_content_rating: profile.max_content_rating.clone(),
            created_at: profile.created_at,
            updated_at: profile.updated_at,
        }
    }
}

/// A user account as exposed via the API. Password hashes and the PIN hash
/// are never included.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct UserResponse {
    pub id: String,
    pub username: String,
    /// Display name; null when the user hasn't set one.
    pub display_name: Option<String>,
    /// Whether this account has admin privileges.
    pub is_admin: bool,
    /// The account's viewer profile — persona, avatar, and content ceiling.
    pub profile: ProfileResponse,
    pub created_at: i64,
    pub updated_at: i64,
}

impl UserResponse {
    /// Build a UserResponse from a user and its profile. The content ceiling
    /// is a profile property; the account carries only credential-context
    /// fields.
    pub fn from_user_and_profile(
        user: &mariner_core::models::User,
        profile: &mariner_core::models::Profile,
    ) -> Self {
        UserResponse {
            id: user.id.to_string(),
            username: user.username.clone(),
            display_name: user.display_name.clone(),
            is_admin: user.is_admin,
            profile: ProfileResponse::from_profile(profile),
            created_at: user.created_at,
            updated_at: user.updated_at,
        }
    }
}

// ── Me: profile preferences ─────────────────────────────────────────────────

/// One profile preference with its effective value and provenance.
#[derive(Debug, Serialize, ToSchema)]
pub struct PreferenceValueResponse {
    pub key: String,
    pub value: serde_json::Value,
    /// "default" | "profile".
    pub source: String,
    /// "bool" | "percent" | "int" | "language" | "oneof".
    pub kind: String,
    /// "playback" | "subtitles" | "accessibility".
    pub section: String,
    /// Allowed tokens for a `oneof` preference (empty otherwise) — sourced
    /// from the registry so the client never hardcodes the option list.
    pub options: Vec<String>,
    /// Inclusive lower bound for an `int` preference (`null` otherwise) —
    /// sourced from the registry so a range control never hardcodes the limit.
    pub min: Option<i64>,
    /// Inclusive upper bound for an `int` preference (`null` otherwise).
    pub max: Option<i64>,
}

/// Every registered preference for the caller's profile.
#[derive(Debug, Serialize, ToSchema)]
pub struct PreferencesResponse {
    pub preferences: Vec<PreferenceValueResponse>,
}

/// Result of setting or resetting a preference.
#[derive(Debug, Serialize, ToSchema)]
pub struct PreferenceAppliedResponse {
    pub key: String,
    pub value: serde_json::Value,
    pub source: String,
    pub applied: bool,
}

/// Result of a successful self-service password change.
#[derive(Debug, Serialize, ToSchema)]
pub struct ChangePasswordResponse {
    /// Always `"password_changed"`.
    pub status: String,
}

impl ChangePasswordResponse {
    /// The single success shape — keeps the status literal out of call sites.
    pub fn changed() -> Self {
        ChangePasswordResponse {
            status: "password_changed".to_owned(),
        }
    }
}

impl PreferenceValueResponse {
    /// Build from a service preference value.
    pub fn from_value(v: &mariner_core::services::PreferenceValue) -> Self {
        PreferenceValueResponse {
            key: v.def.key.to_owned(),
            value: v.value.clone(),
            source: match v.source {
                mariner_core::preferences::PreferenceSource::Default => "default",
                mariner_core::preferences::PreferenceSource::Profile => "profile",
            }
            .to_owned(),
            kind: v.def.kind.as_str().to_owned(),
            section: v.def.section.as_str().to_owned(),
            options: v
                .def
                .kind
                .options()
                .iter()
                .map(|token| (*token).to_owned())
                .collect(),
            min: v.def.kind.bounds().map(|(min, _)| min),
            max: v.def.kind.bounds().map(|(_, max)| max),
        }
    }
}

impl PreferenceAppliedResponse {
    /// Build from a service applied value; `applied` is always true on success.
    pub fn from_applied(a: mariner_core::services::profile::PreferenceApplied) -> Self {
        PreferenceAppliedResponse {
            key: a.key,
            value: a.value,
            source: match a.source {
                mariner_core::preferences::PreferenceSource::Default => "default",
                mariner_core::preferences::PreferenceSource::Profile => "profile",
            }
            .to_owned(),
            applied: true,
        }
    }
}

/// A guest share token as exposed to admins.
///
/// The full token value is included so the admin can build the share link.
/// `expires_at` is `null` for never-expiring tokens; `revoked_at` is `null`
/// while the token is active. Revocation is independent of expiry — a
/// revoked token is dead immediately, even if `expires_at` is still in the
/// future.
#[derive(Debug, Serialize, ToSchema)]
pub struct ShareTokenResponse {
    /// The token value — embed it in the share link sent to the guest.
    pub token: String,
    /// `"library"` or `"item"` — what the token grants access to.
    pub scope_type: String,
    /// The shared library id (`scope_type == "library"`); null otherwise.
    pub library_id: Option<String>,
    /// The shared item id (`scope_type == "item"`); null otherwise.
    pub item_id: Option<String>,
    /// The admin account that issued the token.
    pub created_by: String,
    pub created_at: i64,
    /// Token expiry (Unix seconds); null = never expires.
    pub expires_at: Option<i64>,
    /// Revocation timestamp (Unix seconds); null = active.
    pub revoked_at: Option<i64>,
}

impl ShareTokenResponse {
    /// Build a `ShareTokenResponse` from a domain share token.
    pub fn from_token(token: &ShareToken) -> Self {
        ShareTokenResponse {
            token: token.token.clone(),
            scope_type: token.scope.as_str().to_owned(),
            library_id: token.library_id.as_ref().map(|id| id.to_string()),
            item_id: token.item_id.as_ref().map(|id| id.to_string()),
            created_by: token.created_by.to_string(),
            created_at: token.created_at,
            expires_at: token.expires_at,
            revoked_at: token.revoked_at,
        }
    }
}

/// The guest-side payload for a valid share token — the landing
/// info a guest UI renders from a share link. Exactly one of `library` /
/// `item` is present, matching `scope_type`.
#[derive(Debug, Serialize, ToSchema)]
pub struct GuestShareResponse {
    /// `"library"` or `"item"`.
    pub scope_type: String,
    /// The shared library (with item count); present for library tokens.
    pub library: Option<LibraryResponse>,
    /// The shared item; present for item tokens.
    pub item: Option<ItemResponse>,
    /// Token expiry (Unix seconds); null = never expires.
    pub expires_at: Option<i64>,
}

impl GuestShareResponse {
    /// Build the guest payload for a library-scoped token.
    pub fn for_library(library: LibraryResponse, expires_at: Option<i64>) -> Self {
        GuestShareResponse {
            scope_type: "library".into(),
            library: Some(library),
            item: None,
            expires_at,
        }
    }

    /// Build the guest payload for an item-scoped token.
    pub fn for_item(item: ItemResponse, expires_at: Option<i64>) -> Self {
        GuestShareResponse {
            scope_type: "item".into(),
            library: None,
            item: Some(item),
            expires_at,
        }
    }
}

impl SmartPlaylistResponse {
    /// Build a `SmartPlaylistResponse` from a domain smart playlist.
    pub fn from_playlist(playlist: &SmartPlaylist) -> Self {
        SmartPlaylistResponse {
            id: playlist.id.to_string(),
            name: playlist.name.clone(),
            // Stored rules are guaranteed valid JSON (create-time validation
            // plus the schema's json_valid CHECK), so decoding them to a
            // Value is infallible at this boundary.
            rules: playlist.rules.0.clone(),
            sorts: playlist.sorts.clone(),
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
            // Artwork is served through the local image cache (ADR-068): the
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
    /// (ADR-068 — the poster is the universal fallback).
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
            // Artwork is served through the local image cache (ADR-068); see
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
            first_aired: show.first_aired,
            last_aired: show.last_aired,
            next_aired: show.next_aired,
            average_runtime: show.average_runtime,
            created_at: show.created_at,
            updated_at: show.updated_at,
        }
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
            // Artwork is served through the local image cache (ADR-068); see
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
}

impl ShowDetailResponse {
    /// Build a `ShowDetailResponse` from a service-level show detail (show +
    /// seasons + the aggregated cast/crew rollup + trailers + companies).
    pub fn from_detail(detail: &mariner_core::services::ShowDetail) -> Self {
        ShowDetailResponse {
            show: ShowResponse::from_show(&detail.show),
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
            season: SeasonResponse::from_season(&detail.season),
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

/// One probed audio stream as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct AudioTrackResponse {
    pub track_index: i64,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub channels: Option<i64>,
}

/// One probed subtitle stream as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct SubtitleTrackResponse {
    pub track_index: i64,
    pub codec: Option<String>,
    pub language: Option<String>,
}

/// A media item's probed technical summary.
///
/// All fields are nullable because a music file has no video stream, a video
/// may have no audio stream, and ffprobe can omit fields.
#[derive(Debug, Serialize, ToSchema)]
pub struct TechnicalSummaryResponse {
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub video_profile: Option<String>,
    pub video_pix_fmt: Option<String>,
    pub color_transfer: Option<String>,
    pub color_primaries: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_channels: Option<i64>,
    pub audio_sample_rate: Option<i64>,
    pub resolution_width: Option<i64>,
    pub resolution_height: Option<i64>,
    pub duration_seconds: Option<f64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A media item's probed technical data: the summary row plus
/// audio and subtitle tracks.
///
/// `summary` is `null` when the item has not been probed yet — absence is a
/// normal state (the track lists are empty in that case too).
#[derive(Debug, Serialize, ToSchema)]
pub struct TechnicalInfoResponse {
    /// The probed summary row; `null` when the item has not been probed.
    pub summary: Option<TechnicalSummaryResponse>,
    #[schema(required)]
    pub audio_tracks: Vec<AudioTrackResponse>,
    #[schema(required)]
    pub subtitle_tracks: Vec<SubtitleTrackResponse>,
}

impl TechnicalInfoResponse {
    /// Build a `TechnicalInfoResponse` from a service-level detail.
    pub fn from_detail(detail: &TechnicalInfoDetail) -> Self {
        TechnicalInfoResponse {
            summary: Some(TechnicalSummaryResponse {
                container: detail.summary.container.clone(),
                video_codec: detail.summary.video_codec.clone(),
                video_profile: detail.summary.video_profile.clone(),
                video_pix_fmt: detail.summary.video_pix_fmt.clone(),
                color_transfer: detail.summary.color_transfer.clone(),
                color_primaries: detail.summary.color_primaries.clone(),
                audio_codec: detail.summary.audio_codec.clone(),
                audio_channels: detail.summary.audio_channels,
                audio_sample_rate: detail.summary.audio_sample_rate,
                resolution_width: detail.summary.resolution_width,
                resolution_height: detail.summary.resolution_height,
                duration_seconds: detail.summary.duration_seconds,
                created_at: detail.summary.created_at,
                updated_at: detail.summary.updated_at,
            }),
            audio_tracks: detail
                .audio_tracks
                .iter()
                .map(AudioTrackResponse::from_track)
                .collect(),
            subtitle_tracks: detail
                .subtitle_tracks
                .iter()
                .map(SubtitleTrackResponse::from_track)
                .collect(),
        }
    }

    /// The un-probed shape: `summary` is `null` and both track lists are
    /// empty — absence is a normal state, not an error.
    pub fn empty() -> Self {
        TechnicalInfoResponse {
            summary: None,
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
        }
    }
}

impl AudioTrackResponse {
    /// Build an `AudioTrackResponse` from a domain track row.
    pub fn from_track(track: &MediaAudioTrack) -> Self {
        AudioTrackResponse {
            track_index: track.track_index,
            codec: track.codec.clone(),
            language: track.language.clone(),
            channels: track.channels,
        }
    }
}

impl SubtitleTrackResponse {
    /// Build a `SubtitleTrackResponse` from a domain track row.
    pub fn from_track(track: &MediaSubtitleTrack) -> Self {
        SubtitleTrackResponse {
            track_index: track.track_index,
            codec: track.codec.clone(),
            language: track.language.clone(),
        }
    }
}

/// One discoverable subtitle track as exposed over the API.
///
/// Server-side cache paths (`file_path` / `converted_path`) are deliberately
/// not exposed — they leak the server's filesystem layout. Clients list
/// tracks, then fetch a track's WebVTT via `GET /items/{id}/subtitles/{id}`.
#[derive(Debug, Serialize, ToSchema)]
pub struct SubtitleResponse {
    pub id: String,
    pub media_item_id: String,
    /// ISO 639 code (lowercased); `null` when unknown or unrecognized.
    pub language: Option<String>,
    /// `srt` / `ass` / `vtt`, or the raw codec for unsupported formats
    /// (e.g. `hdmv_pgs_subtitle` — listed but not servable as WebVTT).
    pub format: String,
    /// `embedded` (in the container) or `external` (sidecar file).
    pub source: String,
    /// Forced tracks are shown even when subtitles are off.
    pub forced: bool,
    /// The player should enable this track by default.
    pub is_default: bool,
    /// ffprobe stream index for embedded tracks; `null` for sidecars.
    pub track_index: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl SubtitleResponse {
    /// Build a `SubtitleResponse` from a domain track row.
    pub fn from_subtitle(track: &Subtitle) -> Self {
        SubtitleResponse {
            id: track.id.to_string(),
            media_item_id: track.media_item_id.to_string(),
            language: track.language.clone(),
            format: track.format.clone(),
            source: track.source.as_str().to_owned(),
            forced: track.forced,
            is_default: track.is_default,
            track_index: track.track_index,
            created_at: track.created_at,
            updated_at: track.updated_at,
        }
    }
}

/// A playback resume state as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct PlaybackStateResponse {
    pub media_item_id: String,
    pub position_seconds: f64,
    pub duration_seconds: f64,
    pub completed: bool,
    pub updated_at: i64,
}

impl PlaybackStateResponse {
    /// Build a `PlaybackStateResponse` from a domain playback state row.
    pub fn from_state(state: &PlaybackState) -> Self {
        PlaybackStateResponse {
            media_item_id: state.media_item_id.to_string(),
            position_seconds: state.position_seconds,
            duration_seconds: state.duration_seconds,
            completed: state.completed,
            updated_at: state.updated_at,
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

/// Trickplay manifest returned to the client.
///
/// Contains the sprite sheet URL, grid dimensions, and per-frame
/// timestamp→position mapping. The client uses this to render seek-bar
/// thumbnails.
#[derive(Debug, Serialize, ToSchema)]
pub struct TrickplayManifestResponse {
    /// URL to the sprite sheet JPEG, relative to the API root.
    pub sprite_url: String,
    /// Width of each thumbnail in the sprite grid.
    pub thumb_width: i64,
    /// Height of each thumbnail in the sprite grid.
    pub thumb_height: i64,
    /// Number of columns in the sprite grid.
    pub tile_columns: i64,
    /// Number of rows in the sprite grid.
    pub tile_rows: i64,
    /// Seconds between each sampled frame.
    pub interval_seconds: i64,
    /// Total number of thumbnail frames.
    pub frame_count: i64,
    /// Per-frame entries: `[{ "t": seconds, "x": px, "y": px }, ...]`.
    pub frames: serde_json::Value,
}

impl TrickplayManifestResponse {
    /// Build a `TrickplayManifestResponse` from a domain trickplay row.
    pub fn from_trickplay_data(
        item_id: mariner_core::ItemId,
        data: &mariner_core::models::trickplay::TrickplayData,
    ) -> Self {
        let frames: serde_json::Value =
            serde_json::from_str(&data.manifest_json).unwrap_or_else(|e| {
                tracing::warn!(
                    item_id = %item_id,
                    error = %e,
                    "trickplay manifest JSON is corrupt — returning empty frame list"
                );
                serde_json::Value::Array(vec![])
            });

        Self {
            sprite_url: format!("/api/v1/items/{}/trickplay/sprite.jpg", item_id),
            thumb_width: data.thumb_width,
            thumb_height: data.thumb_height,
            tile_columns: data.tile_columns,
            tile_rows: data.tile_rows,
            interval_seconds: data.interval_seconds,
            frame_count: data.frame_count,
            frames,
        }
    }
}

/// One recent per-item trickplay generation failure (status endpoint).
#[derive(Debug, Serialize, ToSchema)]
pub struct TrickplayFailureResponse {
    /// The media item that failed generation.
    pub item_id: String,
    /// Source file path (the admin's investigation hook).
    pub path: String,
    /// The generation error.
    pub error: String,
}

/// One media marker (chapter / intro / credits segment) — MAR-045.
#[derive(Debug, Serialize, ToSchema)]
pub struct MarkerDto {
    /// Marker row id.
    pub id: String,
    /// `chapter` | `intro` | `credits`.
    pub kind: String,
    /// Absolute start time in seconds.
    pub start_seconds: f64,
    /// Absolute end time in seconds — always present for intro/credits
    /// (the skip target); nullable for point-like chapters.
    pub end_seconds: Option<f64>,
    /// `embedded` | `detection` | `manual` — the precedence order the player
    /// should use per kind (manual > detection > embedded).
    pub source: String,
    /// Confidence for interpreted/detected markers; null for manual and for
    /// plain chapters.
    pub confidence: Option<f64>,
}

impl MarkerDto {
    pub fn from_marker(m: &mariner_core::models::MediaMarker) -> Self {
        use mariner_core::models::{MarkerKind, MarkerSource};
        Self {
            id: m.id.to_string(),
            kind: match m.kind {
                MarkerKind::Chapter => "chapter",
                MarkerKind::Intro => "intro",
                MarkerKind::Credits => "credits",
            }
            .to_owned(),
            start_seconds: m.start_seconds,
            end_seconds: m.end_seconds,
            source: match m.source {
                MarkerSource::Embedded => "embedded",
                MarkerSource::Detection => "detection",
                MarkerSource::Manual => "manual",
            }
            .to_owned(),
            confidence: m.confidence,
        }
    }
}

/// All markers for one media item.
#[derive(Debug, Serialize, ToSchema)]
pub struct MarkersResponse {
    /// Markers in player precedence order per kind (manual > detection >
    /// embedded), then by start time.
    pub markers: Vec<MarkerDto>,
    /// The item's season analysis state — the read-side self-heal signal
    /// (D-10). The player polls while `absent`/`pending` (analysis was just
    /// enqueued by this very read, or is in flight) so a first-watch pill can
    /// appear mid-episode; `completed`/`failed` are terminal. Movies report
    /// `completed` (detection is TV-only, plan A.4).
    pub analysis_status: String,
}

impl MarkersResponse {
    pub fn from_markers(
        markers: &[mariner_core::models::MediaMarker],
        analysis_status: mariner_core::services::MarkerAnalysisState,
    ) -> Self {
        Self {
            markers: markers.iter().map(MarkerDto::from_marker).collect(),
            analysis_status: analysis_status.as_str().to_owned(),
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
    pub fn from_row(r: &mariner_core::models::marker_analysis::FailedAnalysisRow) -> Self {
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

/// Marker analysis worker pool status (API response, MAR-045 phase 2B) — the
/// trickplay-status contract: pool counters + the failed per-show/season rows.
#[derive(Debug, Serialize, ToSchema)]
pub struct MarkerStatusResponse {
    /// Seasons waiting in the queue.
    pub queue_depth: u64,
    /// Tasks completed since the pool started.
    pub total_processed: u64,
    /// Seasons successfully analyzed.
    pub completed: u64,
    /// Seasons whose analysis failed.
    pub failed: u64,
    /// Failed (show, season) rows — the D-7 "surfaced for investigation" list.
    pub failed_seasons: Vec<FailedMarkerAnalysisDto>,
}

impl MarkerStatusResponse {
    pub fn from_parts(
        status: &mariner_core::services::MarkerPoolStatus,
        failed_seasons: Vec<FailedMarkerAnalysisDto>,
    ) -> Self {
        Self {
            queue_depth: status.queue_depth,
            total_processed: status.total_processed,
            completed: status.completed,
            failed: status.failed,
            failed_seasons,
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

/// An interval for a manual marker — both ends required (D-4).
#[derive(Debug, Deserialize, ToSchema)]
pub struct MarkerTimesDto {
    pub start_seconds: f64,
    pub end_seconds: f64,
}

/// Trickplay worker pool status (API response).
#[derive(Debug, Serialize, ToSchema)]
pub struct TrickplayStatusResponse {
    /// Items waiting in the queue.
    pub queue_depth: u64,
    /// Tasks completed since the pool started.
    pub total_processed: u64,
    /// Items successfully generated.
    pub generated: u64,
    /// Items already fresh (skipped).
    pub already_fresh: u64,
    /// Items that failed generation.
    pub failed: u64,
    /// The most recent per-item generation failures (bounded, in-memory —
    /// which items keep failing and why; resets on restart).
    pub recent_failures: Vec<TrickplayFailureResponse>,
}

impl TrickplayStatusResponse {
    pub fn from_pool_status(s: &mariner_core::services::TrickplayPoolStatus) -> Self {
        Self {
            queue_depth: s.queue_depth,
            total_processed: s.total_processed,
            generated: s.generated,
            already_fresh: s.already_fresh,
            failed: s.failed,
            recent_failures: s
                .recent_failures
                .iter()
                .map(|f| TrickplayFailureResponse {
                    item_id: f.item_id.clone(),
                    path: f.path.clone(),
                    error: f.error.clone(),
                })
                .collect(),
        }
    }
}

/// The manual "generate trickplay now" pass result (admin action).
#[derive(Debug, Serialize, ToSchema)]
pub struct TrickplayGenerateResponse {
    /// Library the pass was scoped to; null = every library.
    pub library_id: Option<String>,
    /// Items currently missing a fresh sprite (the pass's target set — the
    /// DB is the queue). May exceed the capped batch size.
    pub total_pending: i64,
    /// Tasks accepted by the worker pool.
    pub enqueued: i64,
    /// Tasks dropped because the pool was saturated — run the pass again
    /// later.
    pub dropped: i64,
}

impl TrickplayGenerateResponse {
    /// Map a service pass report onto the wire format (ADR-019 — handlers
    /// never hand-roll the struct literal).
    pub fn from_report(library_id: Option<String>, report: &TrickplayGenerateReport) -> Self {
        Self {
            library_id,
            total_pending: report.total_pending,
            enqueued: report.enqueued as i64,
            dropped: report.dropped as i64,
        }
    }
}

/// A download record as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct DownloadResponse {
    pub id: String,
    pub user_id: String,
    pub media_item_id: String,
    pub device_id: String,
    pub file_size: i64,
    pub created_at: i64,
    pub expires_at: i64,
}

impl DownloadResponse {
    /// Build a `DownloadResponse` from a domain download row.
    pub fn from_download(d: &mariner_core::models::download::Download) -> Self {
        DownloadResponse {
            id: d.id.to_string(),
            user_id: d.user_id.to_string(),
            media_item_id: d.media_item_id.to_string(),
            device_id: d.device_id.clone(),
            file_size: d.file_size,
            created_at: d.created_at,
            expires_at: d.expires_at,
        }
    }
}

/// One activity-feed entry as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct ActivityFeedEntryDto {
    pub id: String,
    /// The event's stable name (e.g. `library.scanned`).
    pub event_name: String,
    /// The serialized event object, including its `event` field.
    pub event_data: serde_json::Value,
    pub created_at: i64,
}

impl ActivityFeedEntryDto {
    /// Build an entry DTO from a stored feed row.
    pub fn from_entry(e: &mariner_core::models::activity_feed::ActivityFeedEntry) -> Self {
        ActivityFeedEntryDto {
            id: e.id.to_string(),
            event_name: e.event_name.clone(),
            event_data: serde_json::from_str(&e.event_data).unwrap_or(serde_json::Value::Null),
            created_at: e.created_at,
        }
    }
}

/// Paginated activity feed.
#[derive(Debug, Serialize, ToSchema)]
pub struct ActivityFeedResponse {
    pub items: Vec<ActivityFeedEntryDto>,
    /// Total number of stored entries (for pagination metadata).
    pub total: i64,
}

impl ActivityFeedResponse {
    pub fn from_parts(items: Vec<ActivityFeedEntryDto>, total: i64) -> Self {
        ActivityFeedResponse { items, total }
    }
}

/// One webhook config as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct WebhookConfigResponse {
    pub id: String,
    pub url: String,
    pub event_types: Vec<String>,
    pub created_by: String,
    pub created_at: i64,
    pub enabled: bool,
}

impl WebhookConfigResponse {
    /// Build a config DTO from a stored webhook config row.
    pub fn from_config(c: &mariner_core::models::webhook_config::WebhookConfig) -> Self {
        WebhookConfigResponse {
            id: c.id.to_string(),
            url: c.url.clone(),
            event_types: c.parsed_event_types(),
            created_by: c.created_by.to_string(),
            created_at: c.created_at,
            enabled: c.enabled,
        }
    }
}

/// All webhook configs.
#[derive(Debug, Serialize, ToSchema)]
pub struct WebhookConfigsResponse {
    pub items: Vec<WebhookConfigResponse>,
}

impl WebhookConfigsResponse {
    /// Build the config-list DTO from the mapped config rows.
    pub fn new(items: Vec<WebhookConfigResponse>) -> Self {
        WebhookConfigsResponse { items }
    }
}

// ── Admin: system info / storage ────────────────────────────────────────────

/// Aggregate counters for the admin overview dashboard.
#[derive(Debug, Serialize, ToSchema)]
pub struct SystemCountsResponse {
    pub libraries: i64,
    pub items: i64,
    pub missing_items: i64,
    pub shows: i64,
    /// Present items in movie-type libraries.
    pub movies: i64,
    pub users: i64,
    pub active_sessions: i64,
    pub active_downloads: i64,
    pub total_media_bytes: i64,
    /// Present MOVIE-library items needing a metadata match — the unified
    /// needs-review union (flagged for review, on a filename fallback, or
    /// never enriched). TV-library standalone files never count here — they
    /// roll up into their parent show.
    pub needs_review_movies: i64,
    /// TV shows needing enrichment — no poster, or any present episode
    /// lacking real metadata (whole-show count; episodes roll up).
    pub needs_review_shows: i64,
}

impl SystemCountsResponse {
    pub fn from_counts(c: &mariner_core::services::SystemCounts) -> Self {
        SystemCountsResponse {
            libraries: c.libraries,
            items: c.items,
            missing_items: c.missing_items,
            shows: c.shows,
            movies: c.movies,
            users: c.users,
            active_sessions: c.active_sessions,
            active_downloads: c.active_downloads,
            total_media_bytes: c.total_media_bytes,
            needs_review_movies: c.needs_review_movies,
            needs_review_shows: c.needs_review_shows,
        }
    }
}

/// OIDC status as exposed to admins — identity and provisioning flag only,
/// never the client secret.
#[derive(Debug, Serialize, ToSchema)]
pub struct OidcStatusResponse {
    pub issuer_url: Option<String>,
    pub auto_provision: bool,
}

impl OidcStatusResponse {
    pub fn from_status(o: &mariner_core::services::OidcStatus) -> Self {
        OidcStatusResponse {
            issuer_url: o.issuer_url.clone(),
            auto_provision: o.auto_provision,
        }
    }
}

/// Server identity + counters for the admin overview.
#[derive(Debug, Serialize, ToSchema)]
pub struct SystemInfoResponse {
    pub version: String,
    pub server_name: String,
    pub os: String,
    pub arch: String,
    pub hostname: String,
    pub uptime_seconds: u64,
    pub counts: SystemCountsResponse,
    pub oidc: Option<OidcStatusResponse>,
}

impl SystemInfoResponse {
    // DTO-assembly convenience: all eight values come from one `SystemService`
    // snapshot at the single call site; a context struct would add a type
    // for one caller (deliberate ADR-020 exception for DTO constructors).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        version: String,
        server_name: String,
        os: String,
        arch: String,
        hostname: String,
        uptime_seconds: u64,
        counts: SystemCountsResponse,
        oidc: Option<OidcStatusResponse>,
    ) -> Self {
        SystemInfoResponse {
            version,
            server_name,
            os,
            arch,
            hostname,
            uptime_seconds,
            counts,
            oidc,
        }
    }
}

/// Per-library storage footprint.
#[derive(Debug, Serialize, ToSchema)]
pub struct LibraryStorageResponse {
    pub library_id: String,
    pub name: String,
    pub item_count: i64,
    pub present_bytes: i64,
    pub missing_count: i64,
    /// `movie`/`tv`/`music`/`other` — lets the overview group storage by type.
    pub library_type: String,
}

impl LibraryStorageResponse {
    pub fn from_storage(l: &mariner_core::services::LibraryStorage) -> Self {
        LibraryStorageResponse {
            library_id: l.library_id.to_string(),
            name: l.name.clone(),
            item_count: l.item_count,
            present_bytes: l.present_bytes,
            missing_count: l.missing_count,
            library_type: l.library_type.clone(),
        }
    }
}

/// One cache directory's on-disk size.
#[derive(Debug, Serialize, ToSchema)]
pub struct CacheUsageResponse {
    pub name: String,
    pub path: String,
    pub bytes: u64,
}

impl CacheUsageResponse {
    pub fn new(name: &str, path: &std::path::Path, bytes: u64) -> Self {
        CacheUsageResponse {
            name: name.to_owned(),
            path: path.display().to_string(),
            bytes,
        }
    }
}

/// Disk usage of a mounted filesystem.
#[derive(Debug, Serialize, ToSchema)]
pub struct DiskUsageResponse {
    pub path: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_bytes: u64,
}

impl DiskUsageResponse {
    pub fn from_usage(path: &std::path::Path, d: &mariner_core::system::DiskUsage) -> Self {
        DiskUsageResponse {
            path: path.display().to_string(),
            total_bytes: d.total_bytes,
            free_bytes: d.free_bytes,
            used_bytes: d.used_bytes,
        }
    }
}

/// The admin storage page — everything on disk that Mariner owns.
#[derive(Debug, Serialize, ToSchema)]
pub struct StorageResponse {
    pub libraries: Vec<LibraryStorageResponse>,
    pub caches: Vec<CacheUsageResponse>,
    pub data_dir: Option<DiskUsageResponse>,
    pub total_present_bytes: i64,
    pub total_missing_items: i64,
}

impl StorageResponse {
    pub fn new(
        libraries: Vec<LibraryStorageResponse>,
        caches: Vec<CacheUsageResponse>,
        data_dir: Option<DiskUsageResponse>,
        total_present_bytes: i64,
        total_missing_items: i64,
    ) -> Self {
        StorageResponse {
            libraries,
            caches,
            data_dir,
            total_present_bytes,
            total_missing_items,
        }
    }
}

// ── Admin: sessions ─────────────────────────────────────────────────────────

/// One session as exposed to the admin device list.
///
/// Carries the opaque session `id` (the revoke key) and **never** the raw
/// bearer token — the token lives only in the httpOnly cookie and the
/// server-side table.
#[derive(Debug, Serialize, ToSchema)]
pub struct SessionResponse {
    /// Opaque session id — the key for `DELETE /sessions/{id}`.
    pub id: String,
    pub user_id: String,
    pub username: String,
    pub display_name: Option<String>,
    pub created_at: i64,
    pub expires_at: i64,
    /// True when this is the requesting admin's own session.
    pub is_current: bool,
}

impl SessionResponse {
    /// Build a session DTO; `current_token` marks the caller's own session.
    /// The raw token is compared but never serialized.
    pub fn from_session(
        s: &mariner_core::models::session::SessionWithUser,
        current_token: &str,
    ) -> Self {
        SessionResponse {
            id: s.id.to_string(),
            user_id: s.user_id.to_string(),
            username: s.username.clone(),
            display_name: s.display_name.clone(),
            created_at: s.created_at,
            expires_at: s.expires_at,
            is_current: s.token == current_token,
        }
    }
}

// ── Admin: downloads ────────────────────────────────────────────────────────

/// A download row as exposed to admins (any user, expired included).
#[derive(Debug, Serialize, ToSchema)]
pub struct AdminDownloadResponse {
    pub id: String,
    pub item_id: String,
    pub title: String,
    pub size: i64,
    pub file_exists: bool,
    pub created_at: i64,
    pub expires_at: i64,
    pub user_id: String,
    pub username: String,
    pub device_id: String,
}

impl AdminDownloadResponse {
    /// Build an admin download DTO. `title` is the media item's effective
    /// title; `file_exists` is computed in one stat pass by the handler.
    pub fn from_download(
        d: &mariner_core::models::download::DownloadWithUser,
        title: &str,
        file_exists: bool,
    ) -> Self {
        AdminDownloadResponse {
            id: d.id.to_string(),
            item_id: d.media_item_id.to_string(),
            title: title.to_owned(),
            size: d.file_size,
            file_exists,
            created_at: d.created_at,
            expires_at: d.expires_at,
            user_id: d.user_id.to_string(),
            username: d.username.clone(),
            device_id: d.device_id.clone(),
        }
    }
}

// ── Admin: settings ─────────────────────────────────────────────────────────

/// One editable setting with provenance, as exposed to the settings UI.
#[derive(Debug, Serialize, ToSchema)]
pub struct SettingValueResponse {
    pub key: String,
    pub value: serde_json::Value,
    /// "default" | "file" | "env" | "db" — where the value comes from.
    pub source: String,
    /// True = takes effect after a restart.
    pub restart_required: bool,
    pub kind: String,
    pub section: String,
}

/// One read-only display value (bind/port, TLS, cache dirs, providers…).
#[derive(Debug, Serialize, ToSchema)]
pub struct ReadOnlySettingResponse {
    pub key: String,
    pub value: serde_json::Value,
}

/// The full settings snapshot.
#[derive(Debug, Serialize, ToSchema)]
pub struct SettingsResponse {
    pub editable: Vec<SettingValueResponse>,
    pub read_only: Vec<ReadOnlySettingResponse>,
}

impl SettingValueResponse {
    /// Build an editable-setting DTO from a snapshot entry.
    pub fn from_editable(e: &mariner_core::services::EditableSettingInfo) -> Self {
        SettingValueResponse {
            key: e.key.to_owned(),
            value: e.value.clone(),
            source: match e.source {
                mariner_core::config_store::Source::Default => "default",
                mariner_core::config_store::Source::File => "file",
                mariner_core::config_store::Source::Env => "env",
                mariner_core::config_store::Source::Db => "db",
            }
            .to_owned(),
            restart_required: e.restart_required,
            kind: format!("{:?}", e.kind).to_lowercase(),
            section: match e.section {
                mariner_core::config::SettingSection::General => "general",
                mariner_core::config::SettingSection::SignIn => "signin",
                mariner_core::config::SettingSection::Session => "session",
                mariner_core::config::SettingSection::Logging => "logging",
                mariner_core::config::SettingSection::Downloads => "downloads",
                mariner_core::config::SettingSection::Playback => "playback",
                mariner_core::config::SettingSection::Hardware => "hardware",
                mariner_core::config::SettingSection::Streaming => "streaming",
                mariner_core::config::SettingSection::Enrichment => "enrichment",
                mariner_core::config::SettingSection::Events => "events",
            }
            .to_owned(),
        }
    }
}

impl ReadOnlySettingResponse {
    /// Build a read-only display-value DTO from a snapshot entry.
    pub fn from_read_only(r: &mariner_core::services::ReadOnlySettingInfo) -> Self {
        ReadOnlySettingResponse {
            key: r.key.to_owned(),
            value: r.value.clone(),
        }
    }
}

impl SettingsResponse {
    /// Build the full settings-snapshot DTO.
    pub fn from_snapshot(s: &mariner_core::services::SettingsSnapshot) -> Self {
        SettingsResponse {
            editable: s
                .editable
                .iter()
                .map(SettingValueResponse::from_editable)
                .collect(),
            read_only: s
                .read_only
                .iter()
                .map(ReadOnlySettingResponse::from_read_only)
                .collect(),
        }
    }
}

/// The body for `PUT /api/v1/settings/{key}`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateSettingRequest {
    pub value: serde_json::Value,
}

/// Result of a successful set/reset.
#[derive(Debug, Serialize, ToSchema)]
pub struct SettingAppliedResponse {
    pub key: String,
    pub value: serde_json::Value,
    pub source: String,
    pub restart_required: bool,
    pub applied: bool,
}

impl SettingAppliedResponse {
    /// Build from a service result; `applied` is always true on success.
    pub fn from_applied(a: mariner_core::services::SettingApplied) -> Self {
        SettingAppliedResponse {
            key: a.key,
            value: a.value,
            source: match a.source {
                mariner_core::config_store::Source::Default => "default",
                mariner_core::config_store::Source::File => "file",
                mariner_core::config_store::Source::Env => "env",
                mariner_core::config_store::Source::Db => "db",
            }
            .to_owned(),
            restart_required: a.restart_required,
            applied: true,
        }
    }
}

// ── Admin: duplicates ───────────────────────────────────────────────────────

/// One member of a duplicate group.
#[derive(Debug, Serialize, ToSchema)]
pub struct DuplicateItemResponse {
    pub id: String,
    pub title: Option<String>,
    pub path: String,
    pub library_name: String,
    pub size: i64,
}

impl DuplicateItemResponse {
    pub fn from_item(i: &mariner_core::models::media_item::DuplicateItem) -> Self {
        DuplicateItemResponse {
            id: i.id.to_string(),
            title: i.title.clone(),
            path: i.path.clone(),
            library_name: i.library_name.clone(),
            size: i.size,
        }
    }
}

/// A group of probable duplicate files (same size + duration).
#[derive(Debug, Serialize, ToSchema)]
pub struct DuplicateGroupResponse {
    pub size: i64,
    pub duration_seconds: f64,
    pub item_count: i64,
    pub items: Vec<DuplicateItemResponse>,
}

impl DuplicateGroupResponse {
    /// Build a group DTO from the grouped repo row + its (already capped)
    /// member rows in one place.
    pub fn from_group_and_items(
        group: &mariner_core::models::media_item::DuplicateGroup,
        items: &[mariner_core::models::media_item::DuplicateItem],
    ) -> Self {
        DuplicateGroupResponse {
            size: group.size,
            duration_seconds: group.duration_seconds,
            item_count: group.item_count,
            items: items.iter().map(DuplicateItemResponse::from_item).collect(),
        }
    }
}

// ── Admin: health ───────────────────────────────────────────────────────────

/// The machine reason a media item sits in a health bucket. A structured enum
/// (not a free string) so the OpenAPI schema enumerates every value and a new
/// bucket can't ship without its reason type also being registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum HealthReason {
    /// The file disappeared from disk (`missing_since` set).
    Missing,
    /// Enrichment flagged the match for manual review.
    NeedsReview,
    /// The item is stuck with a filename-title fallback (`provider='fallback'`)
    /// awaiting a manual re-match.
    Fallback,
}

/// One item in a health bucket.
#[derive(Debug, Serialize, ToSchema)]
pub struct HealthItemResponse {
    pub id: String,
    pub title: Option<String>,
    pub path: String,
    /// Machine reason. One of `missing` | `needs_review` | `fallback`.
    pub reason: HealthReason,
}

/// A health bucket (missing / needs_review / missing-metadata subgroup).
#[derive(Debug, Serialize, ToSchema)]
pub struct HealthGroupResponse {
    pub count: i64,
    pub items: Vec<HealthItemResponse>,
}

impl HealthGroupResponse {
    /// `count` is the true bucket total — it may exceed `items.len()` when
    /// the item list is capped.
    pub fn new(count: i64, items: Vec<HealthItemResponse>) -> Self {
        HealthGroupResponse { count, items }
    }
}

impl HealthItemResponse {
    pub fn from_item(
        i: &mariner_core::models::media_item::HealthItem,
        reason: HealthReason,
    ) -> Self {
        HealthItemResponse {
            id: i.id.to_string(),
            title: i.title.clone(),
            path: i.path.clone(),
            reason,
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
    pub fn from_missing_item(i: &mariner_core::models::media_item::HealthItem) -> Self {
        Self::from_item_with_bucket(i, None)
    }

    /// Media item from the unified needs-review list — carries its bucket
    /// (`needs_review` | `fallback` | `missing`) for the row badge.
    pub fn from_item_with_bucket(
        i: &mariner_core::models::media_item::HealthItem,
        bucket: Option<&str>,
    ) -> Self {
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
    pub fn from_missing_show(s: &mariner_core::models::tv_show::ShowHealthItem) -> Self {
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

/// One whole-show row in the unified needs-review TV column. Episodes roll up
/// into the show; standalone extras files are a badge, not a count.
#[derive(Debug, Serialize, ToSchema)]
pub struct NeedsReviewShowResponse {
    pub id: String,
    pub title: String,
    /// Why the show is flagged — e.g. "missing poster · 3 episodes without
    /// metadata". Empty when no specific reason applies.
    pub reason: Option<String>,
    /// Standalone TV files (extras, unparseable) in this show's folder that
    /// still need attention — info badge, NOT part of the review count.
    pub unassigned_extras: i64,
}

/// One page of the unified needs-review list (Issue 6) — the health page's
/// Movies / TV Shows columns. Exactly one of `items` / `shows` is populated
/// per `type`; `orphan_extras` is TV-only.
#[derive(Debug, Serialize, ToSchema)]
pub struct NeedsReviewPageResponse {
    /// `"movie"` or `"tv"`.
    pub r#type: String,
    /// True bucket total across ALL pages.
    pub total: i64,
    /// 1-based page number echoed back.
    pub page: i64,
    /// Rows per page (echoed back).
    pub limit: i64,
    /// Movie-kind rows (each carries its `bucket`).
    pub items: Vec<MetadataHealthItemResponse>,
    /// TV-kind rows.
    pub shows: Vec<NeedsReviewShowResponse>,
    /// TV-kind: standalone files whose folder matched no show. Info only —
    /// not a needs-review count.
    pub orphan_extras: i64,
}

impl NeedsReviewPageResponse {
    /// Build one needs-review page from the service result, keyed by the
    /// column kind (movie → `items`, tv → `shows` + extras).
    pub fn from_page(
        kind: mariner_core::services::NeedsReviewKind,
        page: u64,
        limit: u64,
        p: &mariner_core::services::NeedsReviewPage,
    ) -> Self {
        let (r#type, items, shows, orphan_extras) = match kind {
            mariner_core::services::NeedsReviewKind::Movie => (
                "movie".to_owned(),
                p.items
                    .iter()
                    .map(|i| {
                        MetadataHealthItemResponse::from_item_with_bucket(i, i.reason.as_deref())
                    })
                    .collect(),
                Vec::new(),
                0,
            ),
            mariner_core::services::NeedsReviewKind::Tv => (
                "tv".to_owned(),
                Vec::new(),
                p.shows
                    .iter()
                    .map(|s| NeedsReviewShowResponse {
                        id: s.id.to_string(),
                        title: s.title.clone(),
                        reason: (!s.reason.is_empty()).then(|| s.reason.clone()),
                        unassigned_extras: s.unassigned_extras,
                    })
                    .collect(),
                p.orphan_extras,
            ),
        };
        NeedsReviewPageResponse {
            r#type,
            total: p.total,
            page: page as i64,
            limit: limit as i64,
            items,
            shows,
            orphan_extras,
        }
    }
}

/// Per-library pipeline status for the health page.
#[derive(Debug, Serialize, ToSchema)]
pub struct LibraryPipelineStatusResponse {
    pub library_id: String,
    pub name: String,
    pub scan_status: String,
    pub enrichment_status: String,
    pub enrichment_done: i64,
    pub enrichment_total: i64,
    pub enrichment_failed: i64,
    pub probe_status: String,
    pub probe_done: i64,
    pub probe_total: i64,
    pub probe_failed: i64,
}

impl LibraryPipelineStatusResponse {
    pub fn from_library(l: &mariner_core::models::library::Library) -> Self {
        LibraryPipelineStatusResponse {
            library_id: l.id.to_string(),
            name: l.name.clone(),
            scan_status: l.scan_status.as_str().to_owned(),
            enrichment_status: l.enrichment_status.as_str().to_owned(),
            enrichment_done: l.enrichment_done,
            enrichment_total: l.enrichment_total,
            enrichment_failed: l.enrichment_failed,
            probe_status: l.probe_status.as_str().to_owned(),
            probe_done: l.probe_done,
            probe_total: l.probe_total,
            probe_failed: l.probe_failed,
        }
    }
}

/// The aggregate media health report.
#[derive(Debug, Serialize, ToSchema)]
pub struct HealthReportResponse {
    pub checked_at: i64,
    /// "ok" when every bucket is empty, else "attention".
    pub summary: String,
    pub missing: HealthGroupResponse,
    /// Needs-review items and whole TV shows (episodes roll up into their show).
    pub needs_review: BucketSplitResponse,
    /// Items / shows stuck with a filename-title fallback
    /// (`provider = 'fallback'`) awaiting a manual re-match.
    pub fallback: BucketSplitResponse,
    pub missing_metadata: MissingMetadataResponse,
    pub libraries: Vec<LibraryPipelineStatusResponse>,
}

impl HealthReportResponse {
    /// Assemble the report; `summary` is "ok" when every bucket is empty.
    pub fn new(
        checked_at: i64,
        summary: String,
        missing: HealthGroupResponse,
        needs_review: BucketSplitResponse,
        fallback: BucketSplitResponse,
        missing_metadata: MissingMetadataResponse,
        libraries: Vec<LibraryPipelineStatusResponse>,
    ) -> Self {
        HealthReportResponse {
            checked_at,
            summary,
            missing,
            needs_review,
            fallback,
            missing_metadata,
            libraries,
        }
    }
}

// ── Admin: manual metadata resolve (health page) ────────────────────────────

/// Body for `POST /admin/metadata/{item_id}/search` — search one named
/// provider for the item's library type.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ProviderSearchRequest {
    /// Provider display name (case-insensitive), e.g. "tmdb".
    pub provider: String,
    /// Free-text query sent to the provider.
    pub query: String,
}

/// Body for `POST /admin/metadata/{item_id}/apply` — persist the provider
/// entry identified by its provider id.
/// Persist a provider entry (fetched by its provider id) for a media item.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ProviderApplyRequest {
    /// Provider display name (case-insensitive), e.g. "tmdb".
    pub provider: String,
    /// Provider-specific identifier returned by the search step.
    pub provider_id: String,
}

/// What a show still needs after a manual metadata apply — the apply
/// endpoint reports this instead of a bare 204, so the admin doesn't have to
/// re-check the health page to see whether the show cleared.
#[derive(Debug, Serialize, ToSchema)]
pub struct ShowMetadataGapsResponse {
    /// The show has no poster.
    pub missing_poster: bool,
    /// Present episodes still without real metadata (missing row / fallback /
    /// needs-review flag).
    pub incomplete_episodes: i64,
    /// Those episodes' paths (capped) — the actionable list.
    pub episodes: Vec<String>,
}

/// The metadata-apply response for a whole show: confirmation plus the
/// remaining gaps.
#[derive(Debug, Serialize, ToSchema)]
pub struct ApplyShowMetadataResponse {
    /// Always true when the body is present (a body means the apply succeeded).
    pub applied: bool,
    /// Remaining gaps after the apply.
    pub remaining: ShowMetadataGapsResponse,
}

impl ApplyShowMetadataResponse {
    /// Map the core repo's per-show gaps into the response body.
    pub fn from_gaps(gaps: mariner_core::models::tv_show::ShowMetadataGaps) -> Self {
        ApplyShowMetadataResponse {
            applied: true,
            remaining: ShowMetadataGapsResponse {
                missing_poster: gaps.missing_poster,
                incomplete_episodes: gaps.incomplete_episodes,
                episodes: gaps.incomplete_episode_paths,
            },
        }
    }
}

/// One candidate returned by a provider search (the manual-resolve modal's
/// pick list).
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataCandidateResponse {
    pub provider_id: String,
    pub title: String,
    pub year: Option<i64>,
    /// "movie" | "tv" | "music" | other free text.
    pub media_type: String,
}

/// The configured match providers (the modal's provider picker).
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataProvidersResponse {
    /// Distinct match-provider display names, sorted.
    pub names: Vec<String>,
    /// The default (first-configured) match provider per media type, keyed by
    /// library type — the modal preselects this so the admin doesn't guess.
    pub defaults: MetadataProviderDefaults,
}

/// The default match provider per resolvable media type.
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataProviderDefaults {
    /// First-configured movie match provider (e.g. "tmdb"), if any.
    pub movie: Option<String>,
    /// First-configured TV match provider (e.g. "tvdb"), if any.
    pub tv: Option<String>,
    /// First-configured music match provider (e.g. "musicbrainz"), if any.
    pub music: Option<String>,
}

impl MetadataProviderDefaults {
    pub fn new(movie: Option<String>, tv: Option<String>, music: Option<String>) -> Self {
        MetadataProviderDefaults { movie, tv, music }
    }
}

impl MetadataProvidersResponse {
    /// Build the provider-picker DTO from the configured provider names and
    /// the per-type defaults.
    pub fn new(names: Vec<String>, defaults: MetadataProviderDefaults) -> Self {
        MetadataProvidersResponse { names, defaults }
    }
}

impl MetadataCandidateResponse {
    pub fn from_result(r: &mariner_core::metadata::ProviderSearchResult) -> Self {
        MetadataCandidateResponse {
            provider_id: r.provider_id.clone(),
            title: r.title.clone(),
            year: r.year,
            media_type: r.media_type.to_string(),
        }
    }
}

// ── Admin: backups ──────────────────────────────────────────────────────────

/// One backup row.
#[derive(Debug, Serialize, ToSchema)]
pub struct BackupResponse {
    pub id: String,
    pub file_name: String,
    pub size_bytes: i64,
    pub created_at: i64,
    pub created_by: Option<String>,
}

impl BackupResponse {
    /// Build a backup DTO; `file_name` is the file's basename (server-constructed,
    /// never user input).
    pub fn from_backup(b: &mariner_core::models::backup::Backup) -> Self {
        let file_name = std::path::Path::new(&b.file_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("backup.db")
            .to_owned();
        BackupResponse {
            id: b.id.to_string(),
            file_name,
            size_bytes: b.size_bytes,
            created_at: b.created_at,
            created_by: b.created_by.as_ref().map(|u| u.to_string()),
        }
    }
}

/// Restore-accepted response — the UI shows the restart banner.
#[derive(Debug, Serialize, ToSchema)]
pub struct RestoreAcceptedResponse {
    pub restart_required: bool,
    pub message: String,
}

impl RestoreAcceptedResponse {
    /// Build the accepted-restore DTO; `message` is fixed UI copy.
    pub fn new(restart_required: bool, message: String) -> Self {
        RestoreAcceptedResponse {
            restart_required,
            message,
        }
    }
}

// ── Admin: watch stats ──────────────────────────────────────────────────────

/// One calendar month of watched seconds.
#[derive(Debug, Serialize, ToSchema)]
pub struct MonthlyStatResponse {
    /// "YYYY-MM".
    pub month: String,
    pub watched_seconds: i64,
}

impl MonthlyStatResponse {
    pub fn from_month(m: &mariner_core::models::MonthlyWatchStat) -> Self {
        MonthlyStatResponse {
            month: m.month.clone(),
            watched_seconds: m.watched_seconds,
        }
    }
}

/// Per-user watch totals for the user-detail Stats tab.
#[derive(Debug, Serialize, ToSchema)]
pub struct UserStatsResponse {
    pub total_watched_seconds: i64,
    pub total_completed_items: i64,
    pub monthly: Vec<MonthlyStatResponse>,
}

impl UserStatsResponse {
    pub fn from_stats(s: &mariner_core::models::UserWatchStats) -> Self {
        UserStatsResponse {
            total_watched_seconds: s.total_watched_seconds,
            total_completed_items: s.total_completed_items,
            monthly: s
                .monthly
                .iter()
                .map(MonthlyStatResponse::from_month)
                .collect(),
        }
    }
}

// ── Webhook test ────────────────────────────────────────────────────────────

/// Result of a webhook test delivery.
#[derive(Debug, Serialize, ToSchema)]
pub struct WebhookTestResponse {
    pub delivered: bool,
    /// Why delivery failed (upstream HTTP status or transport error) —
    /// surfaced to the admin so the Test button diagnoses. `null` on success.
    pub reason: Option<String>,
}

impl WebhookTestResponse {
    /// Build the test-delivery DTO from the service result.
    pub fn from_result(r: &mariner_core::services::webhook::WebhookTestResult) -> Self {
        WebhookTestResponse {
            delivered: r.delivered,
            reason: r.reason.clone(),
        }
    }
}

// ── Scan schedules ──────────────────────────────────────────────────────────

/// A per-library scan schedule.
#[derive(Debug, Serialize, ToSchema)]
pub struct ScanScheduleResponse {
    pub id: String,
    pub library_id: String,
    pub enabled: bool,
    pub interval_minutes: i64,
    pub next_run_at: Option<i64>,
    pub last_run_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl ScanScheduleResponse {
    /// Build from a domain schedule row.
    pub fn from_schedule(s: &mariner_core::models::scan_schedule::ScanSchedule) -> Self {
        ScanScheduleResponse {
            id: s.id.to_string(),
            library_id: s.library_id.to_string(),
            enabled: s.enabled,
            interval_minutes: s.interval_minutes,
            next_run_at: s.next_run_at,
            last_run_at: s.last_run_at,
            created_at: s.created_at,
            updated_at: s.updated_at,
        }
    }
}

// ── HLS ─────────────────────────────────────────────────────────────────────

/// Response body for a newly-created HLS session (the 200 body of
/// `GET /items/{id}/hls`).
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct HlsSessionResponse {
    session_id: String,
    master_playlist_url: String,
    active_tiers: Vec<String>,
    /// Total item duration in seconds (probed) — the player uses this as the
    /// real seek-bar/timer total instead of the growing transcode window.
    duration_seconds: f64,
    /// Where in the source this session's transcode started (resume / far
    /// seek); 0 = from the beginning.
    start_seconds: f64,
}

impl HlsSessionResponse {
    pub(crate) fn from_info(
        info: &HlsSessionInfo,
        duration_seconds: f64,
        start_seconds: f64,
    ) -> Self {
        Self {
            session_id: info.session_id.clone(),
            master_playlist_url: format!("/api/v1/hls/{}/master.m3u8", info.session_id),
            active_tiers: info.tiers.iter().map(|t| t.name.to_string()).collect(),
            duration_seconds,
            start_seconds,
        }
    }
}

// ── Party mode (MAR-049) ────────────────────────────────────────────────────

/// A party participant as shown in seat lists and transport events.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PartyMemberDto {
    pub(crate) user_id: String,
    pub(crate) display_name: String,
    pub(crate) avatar_key: Option<String>,
}

/// One seat (one user) in the party's seat stack.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PartySeatDto {
    pub(crate) user_id: String,
    pub(crate) display_name: String,
    pub(crate) avatar_key: Option<String>,
    pub(crate) ready: bool,
    /// Whether at least one of the user's party-SSE connections is live.
    pub(crate) connected: bool,
}

/// The shared HLS session a Live party streams from (players attach to it).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PartySessionDto {
    pub(crate) session_id: String,
    /// Media-time window anchor: media time 0 == this content position.
    pub(crate) session_start_seconds: f64,
    pub(crate) tier_names: Vec<String>,
}

/// The authoritative transport snapshot — the server clock clients sync to.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PartyTransportDto {
    pub(crate) playing: bool,
    pub(crate) position_seconds: f64,
    pub(crate) paused_by: Option<PartyMemberDto>,
    pub(crate) session: Option<PartySessionDto>,
}

impl PartyTransportDto {
    fn from_view(view: &PartyTransportView) -> Self {
        Self {
            playing: view.playing,
            position_seconds: view.position_seconds,
            paused_by: view.paused_by.as_ref().map(|m| PartyMemberDto {
                user_id: m.user_id.to_string(),
                display_name: m.display_name.clone(),
                avatar_key: m.avatar_key.clone(),
            }),
            session: view.session.as_ref().map(|s| PartySessionDto {
                session_id: s.session_id.clone(),
                session_start_seconds: s.session_start_seconds,
                tier_names: s.tier_names.clone(),
            }),
        }
    }
}

/// One room-chat entry — a text message or a reaction emoji. Shared by the
/// SSE `party.chat` payload (client-authored typing in `party-types.ts`) and
/// the detail's `recent_chat` backfill. Throw-away: dies with the room.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PartyChatMessageDto {
    /// The room's monotonic message counter — the single order source.
    pub(crate) id: u64,
    /// "text" or "reaction".
    pub(crate) kind: String,
    pub(crate) user_id: String,
    pub(crate) display_name: String,
    pub(crate) avatar_key: Option<String>,
    pub(crate) body: String,
}

impl PartyChatMessageDto {
    pub(crate) fn from_message(message: &PartyChatMessage) -> Self {
        Self {
            id: message.id,
            kind: match message.kind {
                PartyChatKind::Text => "text",
                PartyChatKind::Reaction => "reaction",
            }
            .to_string(),
            user_id: message.user_id.to_string(),
            display_name: message.display_name.clone(),
            avatar_key: message.avatar_key.clone(),
            body: message.body.clone(),
        }
    }
}

/// Full party detail — lobby state, seats, and (when Live) the transport.
#[derive(Debug, Serialize, ToSchema)]
pub struct PartyDetailResponse {
    pub(crate) id: String,
    pub(crate) item_id: String,
    pub(crate) item_title: String,
    /// Artwork proxy URL (placeholder-safe — the proxy 302s when absent).
    pub(crate) poster_url: String,
    pub(crate) state: String,
    pub(crate) created_by: PartyMemberDto,
    pub(crate) seats: Vec<PartySeatDto>,
    pub(crate) transport: Option<PartyTransportDto>,
    pub(crate) duration_seconds: f64,
    /// The room's recent chat (bounded ring) — (re)join backfill; the player
    /// renders it, the lobby ignores it.
    pub(crate) recent_chat: Vec<PartyChatMessageDto>,
}

impl PartyDetailResponse {
    pub(crate) fn from_view(view: &PartyView) -> Self {
        Self {
            id: view.id.to_string(),
            item_id: view.item_id.to_string(),
            item_title: view.item_title.clone(),
            poster_url: format!("/api/v1/items/{}/images/poster", view.item_id),
            state: state_string(view.state),
            created_by: PartyMemberDto {
                user_id: view.created_by.user_id.to_string(),
                display_name: view.created_by.display_name.clone(),
                avatar_key: view.created_by.avatar_key.clone(),
            },
            seats: view
                .seats
                .iter()
                .map(|s| PartySeatDto {
                    user_id: s.user_id.to_string(),
                    display_name: s.display_name.clone(),
                    avatar_key: s.avatar_key.clone(),
                    ready: s.ready,
                    connected: s.connected,
                })
                .collect(),
            transport: view.transport.as_ref().map(PartyTransportDto::from_view),
            duration_seconds: view.duration_seconds,
            recent_chat: view
                .recent_chat
                .iter()
                .map(PartyChatMessageDto::from_message)
                .collect(),
        }
    }
}

/// One row of the party list (nav dropdown / item-page "join" affordance).
#[derive(Debug, Serialize, ToSchema)]
pub struct PartySummaryResponse {
    pub(crate) id: String,
    pub(crate) item_id: String,
    pub(crate) item_title: String,
    pub(crate) poster_url: String,
    pub(crate) state: String,
    pub(crate) seat_count: usize,
    pub(crate) created_by_name: String,
    pub(crate) created_by_avatar_key: Option<String>,
}

impl PartySummaryResponse {
    pub(crate) fn from_summary(summary: &PartySummary) -> Self {
        Self {
            id: summary.id.to_string(),
            item_id: summary.item_id.to_string(),
            item_title: summary.item_title.clone(),
            poster_url: format!("/api/v1/items/{}/images/poster", summary.item_id),
            state: state_string(summary.state),
            seat_count: summary.seat_count,
            created_by_name: summary.created_by_name.clone(),
            created_by_avatar_key: summary.created_by_avatar_key.clone(),
        }
    }
}

fn state_string(state: PartyState) -> String {
    match state {
        PartyState::Lobby => "lobby".to_string(),
        PartyState::Live => "live".to_string(),
    }
}
