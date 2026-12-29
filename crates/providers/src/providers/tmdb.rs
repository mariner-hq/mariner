//! TMDb metadata provider ([`MatchProvider`] over The Movie Database v3 API).
//!
//! Auth is an **API Read Access Token** sent as a `Bearer` header — one
//! credential that works across v3 and v4, unlike the legacy `api_key` query
//! parameter. Endpoints: `/3/search/{movie,tv}`, `/3/{movie,tv}/{id}`,
//! `/3/movie/{id}/release_dates`, `/3/tv/{id}/content_ratings`, and
//! `/3/tv/{id}/season/{n}` for episodes.
//!
//! Sources: <https://developer.themoviedb.org/docs/authentication-application>,
//! <https://developer.themoviedb.org/reference/movie-details>

use async_trait::async_trait;
use futures_util::stream::{self, StreamExt};
use reqwest::StatusCode;
use serde::Deserialize;
use std::time::Duration;

use crate::error::ProviderError;
use crate::http_client::{HttpClient, build_http_client};
use crate::pacing::{ProviderPacerRegistry, RateLimiter};
use crate::traits::{MatchProvider, RateLimit};
use crate::types::{
    ProviderAlternateTitle, ProviderCastMember, ProviderCompany, ProviderContentRating,
    ProviderCrewMember, ProviderEpisode, ProviderGenre, ProviderImage, ProviderMediaType,
    ProviderMetadata, ProviderRemoteId, ProviderSearchResult, ProviderSeason, ProviderTrailer,
    ProviderTranslation,
};
use mariner_types::LibraryType;

const TMDB_API_BASE: &str = "https://api.themoviedb.org/3";

/// TMDb image paths (`poster_path`, `backdrop_path`, …) are relative to this
/// prefix — the API never returns absolute artwork URLs.
const TMDB_IMAGE_BASE: &str = "https://image.tmdb.org/t/p/original";

/// Search-result thumbnails are small enough for a pick list; the detail path
/// still uses [`TMDB_IMAGE_BASE`].
const TMDB_THUMB_BASE: &str = "https://image.tmdb.org/t/p/w342";

/// Prefix that scopes movie ids, e.g. `tmdb-movie-550`.
const PROVIDER_ID_MOVIE_PREFIX: &str = "tmdb-movie-";

/// TMDb's published, language-independent movie/TV genre ids mapped to the
/// canonical catalog keys. Movie and TV lists overlap only where the concept
/// is the same; the shared ids are listed once.
///
/// Sources: <https://developer.themoviedb.org/reference/genre-movie-list> and
/// <https://developer.themoviedb.org/reference/genre-tv-list>.
fn tmdb_genre_key(id: i64) -> Option<&'static str> {
    match id {
        28 => Some("action"),
        12 => Some("adventure"),
        16 => Some("animation"),
        35 => Some("comedy"),
        80 => Some("crime"),
        99 => Some("documentary"),
        18 => Some("drama"),
        10751 => Some("family"),
        14 => Some("fantasy"),
        36 => Some("history"),
        27 => Some("horror"),
        10402 => Some("music"),
        9648 => Some("mystery"),
        10749 => Some("romance"),
        878 => Some("science_fiction"),
        10770 => Some("tv_movie"),
        53 => Some("thriller"),
        10752 => Some("war"),
        37 => Some("western"),
        10759 => Some("action_adventure"),
        10762 => Some("kids"),
        10763 => Some("news"),
        10764 => Some("reality"),
        10765 => Some("sci_fi_fantasy"),
        10766 => Some("soap"),
        10767 => Some("talk"),
        10768 => Some("war_politics"),
        _ => None,
    }
}

/// Prefix that scopes TV ids, e.g. `tmdb-tv-1396`.
const PROVIDER_ID_TV_PREFIX: &str = "tmdb-tv-";

/// Top-level response for `/3/search/movie` and `/3/search/tv`.
#[derive(Debug, Deserialize)]
struct TmdbSearchResponse {
    results: Vec<TmdbSearchResult>,
}

/// A single search result from either movie or TV search. Unknown keys are
/// ignored by serde, so only the fields needed for a [`ProviderSearchResult`]
/// are captured.
#[derive(Debug, Deserialize)]
struct TmdbSearchResult {
    id: i64,
    /// Movie results carry `title`; TV results carry `name` instead.
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    name: Option<String>,
    /// Release date (movie) or first air date (TV) — ISO 8601.
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    first_air_date: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
}

/// <https://developer.themoviedb.org/reference/movie-details>, `belongs_to_collection`.
#[derive(Debug, Deserialize)]
struct TmdbCollection {
    id: Option<i64>,
}

/// Response for `/3/movie/{movie_id}`; verify the returned id on Apply.
#[derive(Debug, Deserialize)]
struct TmdbMovieDetail {
    id: Option<i64>,
    belongs_to_collection: Option<TmdbCollection>,
    #[serde(default)]
    title: Option<String>,
    #[serde(rename = "original_title", default)]
    original_title: Option<String>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    runtime: Option<i32>,
    #[serde(default)]
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: Option<i32>,
    /// TMDb attention signal, normalized into the Mariner popularity aggregate.
    #[serde(default)]
    popularity: Option<f64>,
    #[serde(default)]
    genres: Vec<TmdbGenre>,
    #[serde(default)]
    credits: Option<TmdbCredits>,
    #[serde(default)]
    tagline: Option<String>,
    #[serde(default)]
    budget: Option<i64>,
    #[serde(default)]
    revenue: Option<i64>,
    #[serde(default)]
    status: Option<String>,
    #[serde(rename = "original_language", default)]
    original_language: Option<String>,
    #[serde(rename = "origin_country", default)]
    origin_country: Vec<String>,
    #[serde(rename = "production_companies", default)]
    production_companies: Vec<TmdbCompany>,
    #[serde(rename = "external_ids", default)]
    external_ids: Option<TmdbExternalIds>,
    #[serde(default)]
    videos: Option<TmdbVideos>,
    #[serde(rename = "content_ratings", default)]
    content_ratings: Option<TmdbContentRatingsResponse>,
    /// `append_to_response=translations` (all languages).
    #[serde(default)]
    translations: Option<TmdbTranslationsResponse>,
    /// `append_to_response=alternative_titles`.
    #[serde(rename = "alternative_titles", default)]
    alternative_titles: Option<TmdbAlternativeTitles>,
}

/// Response for `/3/tv/{series_id}`; verify the returned id on Apply.
#[derive(Debug, Deserialize)]
struct TmdbTvDetail {
    // https://developer.themoviedb.org/reference/tv-series-details
    id: Option<i64>,
    number_of_seasons: Option<usize>,
    number_of_episodes: Option<usize>,
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "original_name", default)]
    original_name: Option<String>,
    #[serde(default)]
    first_air_date: Option<String>,
    #[serde(default)]
    last_air_date: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    tagline: Option<String>,
    /// Array of episode runtimes in minutes — use the first if present.
    #[serde(default)]
    episode_run_time: Vec<i32>,
    #[serde(default)]
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: Option<i32>,
    /// TMDb attention signal, normalized into the Mariner popularity aggregate.
    #[serde(default)]
    popularity: Option<f64>,
    #[serde(default)]
    genres: Vec<TmdbGenre>,
    #[serde(default)]
    seasons: Option<Vec<TmdbSeason>>,
    #[serde(default)]
    credits: Option<TmdbCredits>,
    #[serde(default)]
    status: Option<String>,
    #[serde(rename = "original_language", default)]
    original_language: Option<String>,
    #[serde(rename = "origin_country", default)]
    origin_country: Vec<String>,
    #[serde(rename = "production_companies", default)]
    production_companies: Vec<TmdbCompany>,
    #[serde(default)]
    networks: Vec<TmdbCompany>,
    #[serde(rename = "external_ids", default)]
    external_ids: Option<TmdbExternalIds>,
    #[serde(default)]
    videos: Option<TmdbVideos>,
    #[serde(rename = "content_ratings", default)]
    content_ratings: Option<TmdbContentRatingsResponse>,
    /// `append_to_response=translations` (all languages).
    #[serde(default)]
    translations: Option<TmdbTranslationsResponse>,
    /// `append_to_response=alternative_titles`.
    #[serde(rename = "alternative_titles", default)]
    alternative_titles: Option<TmdbAlternativeTitles>,
}

/// `external_ids` block from movie/tv details (via `append_to_response`).
#[derive(Debug, Deserialize)]
struct TmdbExternalIds {
    #[serde(rename = "imdb_id", default)]
    imdb_id: Option<String>,
    #[serde(rename = "tvdb_id", default)]
    tvdb_id: Option<i64>,
    #[serde(rename = "wikidata_id", default)]
    wikidata_id: Option<String>,
}

/// `videos.results[]` (via `append_to_response`) — trailers / clips / BTS.
#[derive(Debug, Deserialize)]
struct TmdbVideos {
    #[serde(default)]
    results: Vec<TmdbVideo>,
}

#[derive(Debug, Deserialize)]
struct TmdbVideo {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    site: Option<String>,
    #[serde(default)]
    r#type: Option<String>,
    #[serde(default)]
    official: Option<bool>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
}

/// Build the `images` variant list from the poster and backdrop URLs. Both
/// come from the detail payload already fetched, so the backdrop costs no extra
/// request; the poster is the universal fallback.
fn artwork_images(poster_url: Option<&str>, backdrop_url: Option<&str>) -> Vec<ProviderImage> {
    let mut images = Vec::with_capacity(2);
    if let Some(p) = poster_url {
        images.push(ProviderImage::new(p, "poster"));
    }
    if let Some(b) = backdrop_url {
        images.push(ProviderImage::new(b, "backdrop"));
    }
    images
}

#[derive(Debug, Deserialize)]
struct TmdbCompany {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    name: Option<String>,
}

/// Response for `/3/movie/{movie_id}/release_dates`; the US entry's
/// `certification` (e.g. "PG-13") is used as the content rating.
/// Source: <https://developer.themoviedb.org/reference/movie-release-dates>
#[derive(Debug, Deserialize)]
struct TmdbReleaseDatesResponse {
    #[serde(default)]
    results: Vec<TmdbReleaseDatesResult>,
}

#[derive(Debug, Deserialize)]
struct TmdbReleaseDatesResult {
    #[serde(rename = "iso_3166_1", default)]
    iso_3166_1: Option<String>,
    #[serde(default)]
    release_dates: Vec<TmdbReleaseDateEntry>,
}

#[derive(Debug, Deserialize)]
struct TmdbReleaseDateEntry {
    #[serde(default)]
    certification: Option<String>,
}

/// Response for `/3/tv/{series_id}/content_ratings`; the US entry's `rating`
/// (e.g. "TV-MA") is used as the content rating.
/// Source: <https://developer.themoviedb.org/reference/tv-series-content-ratings>
#[derive(Debug, Deserialize)]
struct TmdbContentRatingsResponse {
    #[serde(default)]
    results: Vec<TmdbContentRatingEntry>,
}

#[derive(Debug, Deserialize)]
struct TmdbContentRatingEntry {
    #[serde(rename = "iso_3166_1", default)]
    iso_3166_1: Option<String>,
    #[serde(default)]
    rating: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TmdbGenre {
    id: i64,
    name: String,
}

#[derive(Debug, Deserialize)]
struct TmdbCastMember {
    id: i64,
    name: String,
    #[serde(default)]
    character: Option<String>,
    #[serde(default)]
    order: Option<i64>,
    #[serde(default)]
    profile_path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TmdbCrewMember {
    id: i64,
    name: String,
    job: String,
    #[serde(default)]
    profile_path: Option<String>,
}

/// Top-level response for the credits block nested by `append_to_response`.
#[derive(Debug, Deserialize)]
struct TmdbCredits {
    #[serde(default)]
    cast: Vec<TmdbCastMember>,
    #[serde(default)]
    crew: Vec<TmdbCrewMember>,
}

/// A person from `GET /person/{id}`. TMDb's own person id is internal to TMDb;
/// the cross-provider IMDb bridge lives on this record's `imdb_id`.
#[derive(Debug, Deserialize)]
struct TmdbPersonDetail {
    #[serde(rename = "imdb_id", default)]
    imdb_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TmdbSeason {
    season_number: i64,
    #[serde(default)]
    episode_count: Option<i64>,
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    air_date: Option<String>,
}

/// A TV episode from `/3/tv/{id}/season/{n}` (`episodes[]`). TMDb has NO
/// single-call endpoint returning every episode of a series
/// (`append_to_response=episodes` is silently ignored), so episodes require a
/// per-season request. Source: <https://developer.themoviedb.org/reference/tv-season-details>
#[derive(Debug, Deserialize)]
struct TmdbEpisode {
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(rename = "air_date", default)]
    air_date: Option<String>,
    #[serde(rename = "still_path", default)]
    still_path: Option<String>,
    #[serde(rename = "episode_number")]
    episode_number: i64,
    #[serde(rename = "season_number", default)]
    season_number: Option<i64>,
    #[serde(default)]
    runtime: Option<i32>,
    #[serde(rename = "vote_average", default)]
    vote_average: Option<f64>,
    #[serde(rename = "vote_count", default)]
    vote_count: Option<i32>,
    #[serde(rename = "episode_type", default)]
    episode_type: Option<String>,
    #[serde(rename = "production_code", default)]
    production_code: Option<String>,
}

/// Top-level response for `/3/tv/{id}/season/{n}`; only what populates
/// [`ProviderSeason::episodes`] and [`ProviderSeason::trailers`] is captured.
#[derive(Debug, Deserialize)]
struct TmdbSeasonDetail {
    id: Option<i64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    episodes: Option<Vec<TmdbEpisode>>,
    /// `append_to_response=videos` — season-level trailers/clips.
    #[serde(default)]
    videos: Option<TmdbVideos>,
    #[serde(default)]
    translations: Option<TmdbTranslationsResponse>,
}

/// `translations` block (movie/tv/season). Source:
/// <https://developer.themoviedb.org/reference/movie-translations> and
/// <https://developer.themoviedb.org/reference/tv-series-translations>.
#[derive(Debug, Deserialize, Default)]
struct TmdbTranslationsResponse {
    #[serde(default)]
    translations: Vec<TmdbTranslation>,
}

#[derive(Debug, Deserialize)]
struct TmdbTranslation {
    #[serde(rename = "iso_639_1", default)]
    iso_639_1: Option<String>,
    #[serde(default)]
    data: Option<TmdbTranslationData>,
}

#[derive(Debug, Deserialize)]
struct TmdbTranslationData {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    tagline: Option<String>,
}

/// `alternative_titles` block: movies carry `titles`, TV carries `results`.
/// Source: <https://developer.themoviedb.org/reference/movie-alternative-titles>.
#[derive(Debug, Deserialize, Default)]
struct TmdbAlternativeTitles {
    #[serde(default)]
    titles: Vec<TmdbAlternativeTitle>,
    #[serde(default)]
    results: Vec<TmdbAlternativeTitle>,
}

#[derive(Debug, Deserialize)]
struct TmdbAlternativeTitle {
    #[serde(rename = "iso_3166_1", default)]
    iso_3166_1: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

fn translations_from_tmdb(response: Option<&TmdbTranslationsResponse>) -> Vec<ProviderTranslation> {
    let Some(response) = response else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for tr in &response.translations {
        let Some(language) = tr
            .iso_639_1
            .as_deref()
            .and_then(mariner_types::normalize_language)
            .filter(|l| mariner_types::is_supported_metadata_language(l))
        else {
            continue;
        };
        let Some(data) = &tr.data else { continue };
        let title = data.title.as_deref().or(data.name.as_deref());
        if let Some(title) = title.filter(|v| !v.trim().is_empty()) {
            out.push(ProviderTranslation {
                language: language.clone(),
                field: "title".to_owned(),
                value: title.to_owned(),
            });
        }
        if let Some(overview) = data.overview.as_deref().filter(|v| !v.trim().is_empty()) {
            out.push(ProviderTranslation {
                language: language.clone(),
                field: "overview".to_owned(),
                value: overview.to_owned(),
            });
        }
        if let Some(tagline) = data.tagline.as_deref().filter(|v| !v.trim().is_empty()) {
            out.push(ProviderTranslation {
                language,
                field: "tagline".to_owned(),
                value: tagline.to_owned(),
            });
        }
    }
    out
}

/// Base-language detail fields used to complete missing translations.
#[derive(Clone, Copy)]
struct TmdbBaseText<'a> {
    language: &'a str,
    title: Option<&'a str>,
    overview: Option<&'a str>,
    tagline: Option<&'a str>,
    original_title: Option<&'a str>,
    original_language: Option<&'a str>,
}

fn set_translation(
    out: &mut Vec<ProviderTranslation>,
    language: &str,
    field: &str,
    value: Option<&str>,
) {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return;
    };
    // A localized detail response is authoritative over a translations-payload
    // entry (TMDb sometimes leaves an English fallback in the latter).
    out.retain(|t| !(t.language == language && t.field == field));
    out.push(ProviderTranslation {
        language: language.to_owned(),
        field: field.to_owned(),
        value: value.to_owned(),
    });
}

/// Drop untranslated fallbacks from a translations payload once the base
/// fields are known: a non-base language entry identical to the base title or
/// overview (or the original title it couldn't translate) must not be stored
/// as that language's translation.
fn sanitize_translations(out: &mut Vec<ProviderTranslation>, base: TmdbBaseText<'_>) {
    let base_language = base.language;
    let original_language = base
        .original_language
        .and_then(mariner_types::normalize_language);
    out.retain(|t| {
        let language = t.language.as_str();
        if language == base_language {
            return true;
        }
        let value = t.value.trim();
        match t.field.as_str() {
            "title" | "name" => {
                !is_base_fallback(value, base.title, language, base_language)
                    && !is_untranslated_fallback(
                        value,
                        base.original_title,
                        language,
                        original_language.as_deref(),
                    )
            }
            "overview" => !is_base_fallback(value, base.overview, language, base_language),
            "tagline" => !is_base_fallback(value, base.tagline, language, base_language),
            _ => true,
        }
    });
}

fn is_untranslated_fallback(
    value: &str,
    original_title: Option<&str>,
    language: &str,
    original_language: Option<&str>,
) -> bool {
    if original_language == Some(language) {
        return false;
    }
    original_title.is_some_and(|original| {
        mariner_types::normalize_name(original) == mariner_types::normalize_name(value)
    })
}

fn is_base_fallback(
    value: &str,
    base_value: Option<&str>,
    language: &str,
    base_language: &str,
) -> bool {
    if language == base_language {
        return false;
    }
    base_value.is_some_and(|base| {
        mariner_types::normalize_name(base) == mariner_types::normalize_name(value)
    })
}

fn apply_person_name_translations(
    cast: &mut [ProviderCastMember],
    crew: &mut [ProviderCrewMember],
    localized: &std::collections::HashMap<String, std::collections::HashMap<i64, String>>,
) {
    for (language, names) in localized {
        for member in cast.iter_mut() {
            if let Some(id) = member
                .provider_id
                .as_deref()
                .and_then(|id| id.parse::<i64>().ok())
                && let Some(name) = names.get(&id)
                && name != &member.name
            {
                member.translations.push(ProviderTranslation {
                    language: language.clone(),
                    field: "name".to_owned(),
                    value: name.clone(),
                });
            }
        }
        for member in crew.iter_mut() {
            if let Some(id) = member
                .provider_id
                .as_deref()
                .and_then(|id| id.parse::<i64>().ok())
                && let Some(name) = names.get(&id)
                && name != &member.name
            {
                member.translations.push(ProviderTranslation {
                    language: language.clone(),
                    field: "name".to_owned(),
                    value: name.clone(),
                });
            }
        }
    }
}

fn alternate_titles_from_tmdb(
    response: Option<&TmdbAlternativeTitles>,
) -> Vec<ProviderAlternateTitle> {
    let Some(response) = response else {
        return Vec::new();
    };
    response
        .titles
        .iter()
        .chain(response.results.iter())
        .filter_map(|alt| {
            let title = alt.title.as_deref()?.trim();
            if title.is_empty() {
                return None;
            }
            let language = alt
                .iso_3166_1
                .as_deref()
                .and_then(mariner_types::country_supported_language)?;
            Some(ProviderAlternateTitle {
                language: Some(language.to_owned()),
                title: title.to_owned(),
            })
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct TmdbErrorResponse {
    #[serde(default)]
    status_code: Option<i32>,
    #[serde(default)]
    status_message: Option<String>,
}

/// A metadata provider that queries The Movie Database (TMDb) v3 API.
///
/// # Example
///
/// ```rust,ignore
/// use mariner_providers::tmdb::TmdbProvider;
/// use mariner_providers::ProviderPacerRegistry;
///
/// let pacers = ProviderPacerRegistry::new();
/// let provider = TmdbProvider::new("your_access_token".into(), None, &pacers);
/// ```
pub struct TmdbProvider {
    client: HttpClient,
    /// TMDb API Read Access Token (Bearer token), not the v3 `api_key`.
    access_token: String,
    /// Overridable in tests via `with_mock_base`.
    base_url: String,
    /// BCP 47 language tag (e.g. "en-US") sent as the `language` parameter.
    language: String,
    /// Per-process person-id → remote-ids cache: the IMDb bridge is a dedicated
    /// `GET /person/{id}` call per distinct cast/crew member, and a franchise's
    /// shared cast would otherwise be re-fetched for every item. Successes
    /// only, so a failed fetch is retried next time.
    person_ids_cache: std::sync::Mutex<std::collections::HashMap<i64, Vec<ProviderRemoteId>>>,
    /// Shared with the gateway through [`ProviderPacerRegistry`] so the
    /// `person/{id}` harvest fan-out and gateway requests draw from one bucket.
    pacer: std::sync::Arc<RateLimiter>,
}

/// Configuration for constructing a [`TmdbProvider`] pointed at a mock server.
#[cfg(test)]
pub struct MockBaseConfig {
    pub access_token: String,
    pub client: HttpClient,
    pub base_url: String,
    pub language: String,
}

/// Build the provider-id registry keys from a TMDb `external_ids` block. The
/// IMDb id is the cross-provider bridge used by TVDb too; `tvdb_id` proves the
/// direct TVDb↔TMDb link for shows.
fn remote_ids_from_external(e: &TmdbExternalIds) -> Vec<ProviderRemoteId> {
    let mut ids = Vec::new();
    if let Some(imdb) = &e.imdb_id {
        ids.push(ProviderRemoteId {
            source: "imdb".to_owned(),
            id: imdb.clone(),
        });
    }
    if let Some(tvdb) = e.tvdb_id {
        ids.push(ProviderRemoteId {
            source: "tvdb".to_owned(),
            id: tvdb.to_string(),
        });
    }
    if let Some(wikidata) = &e.wikidata_id {
        ids.push(ProviderRemoteId {
            source: "wikidata".to_owned(),
            id: wikidata.clone(),
        });
    }
    ids
}

/// Resolve a TMDb video `key`+`site` into a watchable URL (YouTube / Vimeo).
fn video_url(site: Option<&str>, key: &str) -> String {
    match site {
        Some("Vimeo") => format!("https://vimeo.com/{key}"),
        _ => format!("https://www.youtube.com/watch?v={key}"),
    }
}

/// Adapt the shared ISO 639-1 base language to TMDb's BCP 47 tag shape.
struct TmdbSearchEndpoint<'a> {
    endpoint: &'a str,
    prefix: &'a str,
    provider_media_type: ProviderMediaType,
    year_param: &'a str,
}

fn tmdb_language_tag(language: &str) -> String {
    let base = mariner_types::normalize_language(language)
        .unwrap_or_else(|| language.trim().to_ascii_lowercase());
    match base.as_str() {
        "en" => "en-US".to_owned(),
        "ar" => "ar-SA".to_owned(),
        "de" => "de-DE".to_owned(),
        "es" => "es-ES".to_owned(),
        "fr" => "fr-FR".to_owned(),
        "pt" => "pt-PT".to_owned(),
        other => other.to_owned(),
    }
}

/// Map a TMDb video object to a [`ProviderTrailer`], keeping `site` and
/// `published_at` (both have dedicated storage columns).
fn trailer_from_video(vid: &TmdbVideo) -> Option<ProviderTrailer> {
    let key = vid.key.as_ref()?;
    Some(ProviderTrailer {
        name: vid.name.clone(),
        url: Some(video_url(vid.site.as_deref(), key)),
        language: None,
        runtime: None,
        kind: vid.r#type.clone(),
        is_official: vid.official,
        provider_id: vid.id.clone(),
        site: vid.site.clone(),
        published_at: mariner_types::iso_date_to_epoch(vid.published_at.as_deref()),
    })
}

impl TmdbProvider {
    /// TMDb's documented rate limit - used by [`rate_limit`](Self::rate_limit)
    /// and the shared pacer registration so the two can never drift apart.
    fn rate_limit_config() -> RateLimit {
        RateLimit {
            requests: 40,
            window: Duration::from_secs(1),
            source: "TMDb docs § Rate Limiting — ~40 req/s soft ceiling",
        }
    }

    /// Create a provider pointed at the live TMDb API. `access_token` is a
    /// TMDb API Read Access Token (v4 auth), not a legacy v3 `api_key`;
    /// `language` is a BCP 47 tag (defaults to "en-US").
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ProviderFailure`] if the HTTP client cannot be
    /// initialised.
    pub fn new(
        access_token: String,
        language: Option<String>,
        pacers: &ProviderPacerRegistry,
    ) -> Result<Self, ProviderError> {
        let client = build_http_client()?;
        Ok(Self {
            client,
            access_token,
            base_url: TMDB_API_BASE.to_string(),
            language: language.unwrap_or_else(|| "en-US".to_string()),
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            pacer: pacers.register("tmdb", &Self::rate_limit_config()),
        })
    }

    /// Create a provider with a custom HTTP client (own pool, timeouts, TLS).
    pub fn with_client(
        access_token: String,
        client: HttpClient,
        language: Option<String>,
        pacers: &ProviderPacerRegistry,
    ) -> Self {
        Self {
            client,
            access_token,
            base_url: TMDB_API_BASE.to_string(),
            language: language.unwrap_or_else(|| "en-US".to_string()),
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            pacer: pacers.register("tmdb", &Self::rate_limit_config()),
        }
    }

    /// Create a provider pointed at a mock server (test-only). `base_url` must
    /// include the mock URI *plus* `/3` so `api_url("search/movie")` produces
    /// e.g. `http://127.0.0.1:12345/3/search/movie`.
    #[cfg(test)]
    pub fn with_mock_base(config: MockBaseConfig, pacers: &ProviderPacerRegistry) -> Self {
        Self {
            client: config.client,
            access_token: config.access_token,
            base_url: config.base_url,
            language: config.language,
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            pacer: pacers.register("tmdb", &Self::rate_limit_config()),
        }
    }

    /// Return the effective API base URL.
    fn api_base(&self) -> &str {
        // A MockBaseConfig may have been built with an empty base_url; fall
        // back to the real TMDb URL rather than producing "/search/movie".
        if self.base_url.is_empty() {
            TMDB_API_BASE
        } else {
            &self.base_url
        }
    }

    fn api_url(&self, path: &str) -> String {
        format!("{}/{}", self.api_base(), path)
    }

    fn auth_header(&self) -> String {
        format!("Bearer {}", self.access_token)
    }

    /// Build a full poster URL from a relative `poster_path`; `None` (or an
    /// empty path) yields `None`.
    fn poster_url(path: Option<&str>) -> Option<String> {
        let p = path?;
        if p.is_empty() {
            None
        } else {
            Some(format!("{TMDB_IMAGE_BASE}{p}"))
        }
    }

    /// One TMDb search in one language, trying the server-side year filter
    /// first and retrying without it when the filtered search is empty.
    async fn search_in_language(
        &self,
        spec: &TmdbSearchEndpoint<'_>,
        query: &str,
        tag: &str,
        year: Option<i64>,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        let mut effective_year = year;
        loop {
            let year_str = effective_year.map(|y| y.to_string());
            let mut params: Vec<(&str, &str)> = vec![("query", query), ("language", tag)];
            if let Some(year_str) = year_str.as_deref() {
                params.push((spec.year_param, year_str));
            }
            let body: TmdbSearchResponse = self.get_json(spec.endpoint, &params).await?;
            let results: Vec<ProviderSearchResult> = body
                .results
                .into_iter()
                .map(|r| {
                    let title = r.title.or(r.name).unwrap_or_default();
                    let year = r
                        .release_date
                        .or(r.first_air_date)
                        .as_ref()
                        .and_then(|d| d.split('-').next())
                        .and_then(|y| y.parse::<i64>().ok());
                    ProviderSearchResult {
                        provider_id: format!("{}{}", spec.prefix, r.id),
                        title,
                        year,
                        media_type: spec.provider_media_type.clone(),
                        poster_url: r.poster_path.map(|path| format!("{TMDB_THUMB_BASE}{path}")),
                    }
                })
                .collect();
            if results.is_empty() && effective_year.is_some() {
                effective_year = None;
                continue;
            }
            if results.is_empty() {
                return Err(ProviderError::NotFound(query.to_string()));
            }
            return Ok(results);
        }
    }

    /// Base language requested for detail payloads (normalized ISO 639-1).
    fn base_language(&self) -> String {
        mariner_types::normalize_language(&self.language).unwrap_or_else(|| "en".to_owned())
    }

    /// Fill supported-language titles/overviews and harvest localized cast/crew
    /// names. TMDb's translations payload sometimes leaves `title`/`name` empty
    /// (especially Arabic) even though the localized details endpoint returns
    /// it, so each non-base supported language is fetched once with credits.
    async fn fill_movie_translations_and_people(
        &self,
        tmdb_id: &str,
        out: &mut Vec<ProviderTranslation>,
        base: TmdbBaseText<'_>,
        replacement: bool,
    ) -> Result<
        std::collections::HashMap<String, std::collections::HashMap<i64, String>>,
        ProviderError,
    > {
        let base_language = base.language.to_owned();
        sanitize_translations(
            out,
            TmdbBaseText {
                language: &base_language,
                ..base
            },
        );
        if mariner_types::is_supported_metadata_language(&base_language) {
            set_translation(out, &base_language, "title", base.title);
            set_translation(out, &base_language, "overview", base.overview);
            set_translation(out, &base_language, "tagline", base.tagline);
        }
        let mut people_names = std::collections::HashMap::new();
        let path = format!("movie/{tmdb_id}");
        for language in mariner_types::SUPPORTED_METADATA_LANGUAGES
            .iter()
            .copied()
            .filter(|language| *language != base_language)
        {
            let tag = tmdb_language_tag(language);
            self.pacer.acquire().await;
            let detail = self
                .get_json::<TmdbMovieDetail>(
                    &path,
                    &[
                        ("language", tag.as_str()),
                        ("append_to_response", "credits"),
                    ],
                )
                .await;
            let Some(detail) = super::supplement(detail, replacement)? else {
                continue;
            };
            super::verify_response_id(tmdb_id, detail.id, replacement)?;
            let original_language = base
                .original_language
                .and_then(mariner_types::normalize_language);
            let title = detail.title.as_deref().filter(|title| {
                !is_untranslated_fallback(
                    title,
                    base.original_title,
                    language,
                    original_language.as_deref(),
                )
            });
            set_translation(out, language, "title", title);
            let overview = detail
                .overview
                .as_deref()
                .filter(|value| !is_base_fallback(value, base.overview, language, &base_language));
            set_translation(out, language, "overview", overview);
            let tagline = detail
                .tagline
                .as_deref()
                .filter(|value| !is_base_fallback(value, base.tagline, language, &base_language));
            set_translation(out, language, "tagline", tagline);
            if let Some(credits) = detail.credits {
                let mut names = std::collections::HashMap::new();
                for c in credits.cast {
                    if !c.name.trim().is_empty() {
                        names.insert(c.id, c.name);
                    }
                }
                for c in credits.crew {
                    if !c.name.trim().is_empty() {
                        names.insert(c.id, c.name);
                    }
                }
                if !names.is_empty() {
                    people_names.insert(language.to_owned(), names);
                }
            }
        }
        Ok(people_names)
    }

    async fn fill_tv_translations_and_people(
        &self,
        tmdb_id: &str,
        out: &mut Vec<ProviderTranslation>,
        base: TmdbBaseText<'_>,
        replacement: bool,
    ) -> Result<
        std::collections::HashMap<String, std::collections::HashMap<i64, String>>,
        ProviderError,
    > {
        let base_language = base.language.to_owned();
        sanitize_translations(
            out,
            TmdbBaseText {
                language: &base_language,
                ..base
            },
        );
        if mariner_types::is_supported_metadata_language(&base_language) {
            set_translation(out, &base_language, "title", base.title);
            set_translation(out, &base_language, "overview", base.overview);
            set_translation(out, &base_language, "tagline", base.tagline);
        }
        let mut people_names = std::collections::HashMap::new();
        let path = format!("tv/{tmdb_id}");
        for language in mariner_types::SUPPORTED_METADATA_LANGUAGES
            .iter()
            .copied()
            .filter(|language| *language != base_language)
        {
            let tag = tmdb_language_tag(language);
            self.pacer.acquire().await;
            let detail = self
                .get_json::<TmdbTvDetail>(
                    &path,
                    &[
                        ("language", tag.as_str()),
                        ("append_to_response", "credits"),
                    ],
                )
                .await;
            let Some(detail) = super::supplement(detail, replacement)? else {
                continue;
            };
            super::verify_response_id(tmdb_id, detail.id, replacement)?;
            let original_language = base
                .original_language
                .and_then(mariner_types::normalize_language);
            let title = detail.name.as_deref().filter(|title| {
                !is_untranslated_fallback(
                    title,
                    base.original_title,
                    language,
                    original_language.as_deref(),
                )
            });
            set_translation(out, language, "title", title);
            let overview = detail
                .overview
                .as_deref()
                .filter(|value| !is_base_fallback(value, base.overview, language, &base_language));
            set_translation(out, language, "overview", overview);
            let tagline = detail
                .tagline
                .as_deref()
                .filter(|value| !is_base_fallback(value, base.tagline, language, &base_language));
            set_translation(out, language, "tagline", tagline);
            if let Some(credits) = detail.credits {
                let mut names = std::collections::HashMap::new();
                for c in credits.cast {
                    if !c.name.trim().is_empty() {
                        names.insert(c.id, c.name);
                    }
                }
                for c in credits.crew {
                    if !c.name.trim().is_empty() {
                        names.insert(c.id, c.name);
                    }
                }
                if !names.is_empty() {
                    people_names.insert(language.to_owned(), names);
                }
            }
        }
        Ok(people_names)
    }

    /// Pick the best content rating: the US certification, else the first
    /// non-empty certification from any country.
    fn pick_certification(results: &[TmdbReleaseDatesResult]) -> Option<String> {
        for entry in results {
            if entry.iso_3166_1.as_deref() == Some("US") {
                for rd in &entry.release_dates {
                    if let Some(ref cert) = rd.certification
                        && !cert.is_empty()
                    {
                        return Some(cert.clone());
                    }
                }
            }
        }
        // Fallback: any entry with a non-empty certification.
        for entry in results {
            for rd in &entry.release_dates {
                if let Some(ref cert) = rd.certification
                    && !cert.is_empty()
                {
                    return Some(cert.clone());
                }
            }
        }
        None
    }

    /// Pick the best TV content rating — US preferred, else any non-empty one.
    fn pick_tv_rating(results: &[TmdbContentRatingEntry]) -> Option<String> {
        for entry in results {
            if entry.iso_3166_1.as_deref() == Some("US")
                && let Some(ref rating) = entry.rating
                && !rating.is_empty()
            {
                return Some(rating.clone());
            }
        }
        for entry in results {
            if let Some(ref rating) = entry.rating
                && !rating.is_empty()
            {
                return Some(rating.clone());
            }
        }
        None
    }

    /// Fetch the movie's content rating from the release-dates endpoint.
    async fn fetch_movie_content_rating(
        &self,
        rating_path: &str,
    ) -> Result<Option<String>, ProviderError> {
        let body: TmdbReleaseDatesResponse = self.get_json(rating_path, &[]).await?;
        Ok(Self::pick_certification(&body.results))
    }

    /// Fetch the series' content rating.
    async fn fetch_tv_content_rating(
        &self,
        content_ratings_path: &str,
    ) -> Result<Option<String>, ProviderError> {
        let body: TmdbContentRatingsResponse = self.get_json(content_ratings_path, &[]).await?;
        Ok(Self::pick_tv_rating(&body.results))
    }

    /// Startup credential probe — one authenticated request so a bad read
    /// access token is caught at boot. `InvalidCredentials` disables the
    /// provider; transient failures keep it, since requests retry naturally.
    pub async fn validate_credentials(&self) -> Result<(), ProviderError> {
        self.get_json::<serde_json::Value>("configuration", &[])
            .await
            .map(|_| ())
    }

    /// Send a GET request, map the known error statuses, and deserialize.
    ///
    /// Transient 429s (the shared ~40 req/s soft ceiling) are retried twice
    /// with a short linear backoff before surfacing
    /// [`ProviderError::RateLimited`], so one burst from another consumer does
    /// not fail the whole item.
    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ProviderError> {
        let url = self.api_url(path);

        // The request must be re-built per attempt — the reqwest builder (and
        // the response body) is consumed by `send`.
        let mut attempts = 0u32;
        loop {
            attempts += 1;
            let response = self
                .client
                .get(&url)
                .header("Authorization", self.auth_header())
                .query(query)
                .send()
                .await
                .map_err(|e| ProviderError::ProviderFailure(format!("HTTP request failed: {e}")))?;

            let status = response.status();

            if status == StatusCode::TOO_MANY_REQUESTS {
                if attempts < 3 {
                    tokio::time::sleep(Duration::from_millis(250 * attempts as u64)).await;
                    continue;
                }
                return Err(ProviderError::RateLimited(
                    "TMDb rate limit exceeded".to_string(),
                ));
            }

            if status == StatusCode::UNAUTHORIZED {
                // Parse the error body for a better message; fall back to a
                // default if it is not JSON.
                let body: TmdbErrorResponse = response.json().await.unwrap_or(TmdbErrorResponse {
                    status_code: Some(7),
                    status_message: Some("Invalid API key".into()),
                });
                return Err(ProviderError::InvalidCredentials(format!(
                    "TMDb authentication failed (status={}): {}",
                    body.status_code.unwrap_or(7),
                    body.status_message.as_deref().unwrap_or("unknown error")
                )));
            }

            if status == StatusCode::NOT_FOUND {
                return Err(ProviderError::NotFound(format!(
                    "TMDb returned 404 for {path}"
                )));
            }

            if !status.is_success() {
                return Err(ProviderError::ProviderFailure(format!(
                    "TMDb returned HTTP {status}"
                )));
            }

            return response.json().await.map_err(|e| {
                ProviderError::ProviderFailure(format!("failed to parse TMDb response: {e}"))
            });
        }
    }

    /// Harvest the cross-provider `remote_ids` (the IMDb id) for each distinct
    /// person id seen in a credits block.
    ///
    /// TMDb credits carry only TMDb's own person `id`, so the IMDb id needs one
    /// `GET /person/{id}` per distinct person. Those calls run concurrently
    /// under a small fan-out because a 30–60-person cast otherwise costs N
    /// sequential round trips and dominates per-item latency; the bound keeps
    /// the burst under TMDb's soft ceiling, and failures are lenient (a person
    /// just yields no ids). Results are cached per person so a franchise's
    /// shared cast is fetched once per process.
    async fn people_remote_ids(
        &self,
        person_ids: impl IntoIterator<Item = i64>,
        language: &str,
    ) -> std::collections::HashMap<i64, Vec<ProviderRemoteId>> {
        /// Cap on concurrent `person/{id}` fetches per harvest call.
        const FANOUT: usize = 8;

        let mut ids_by_person: std::collections::HashMap<i64, Vec<ProviderRemoteId>> =
            std::collections::HashMap::new();
        let mut uncached: Vec<i64> = Vec::new();
        for id in person_ids {
            if let Some(cached) = self
                .person_ids_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .cloned()
            {
                ids_by_person.insert(id, cached);
            } else if !uncached.contains(&id) {
                uncached.push(id);
            }
        }
        if uncached.is_empty() {
            return ids_by_person;
        }

        let lang = language.to_owned();
        let fetched: Vec<(i64, Result<TmdbPersonDetail, ProviderError>)> =
            stream::iter(uncached.iter().copied())
                .map(|id| {
                    let lang = lang.clone();
                    async move {
                        // Shared with the gateway, so search, details and the
                        // person harvest all draw from one 40 req/s bucket.
                        self.pacer.acquire().await;
                        let detail = self
                            .get_json::<TmdbPersonDetail>(
                                &format!("person/{id}"),
                                &[("language", lang.as_str())],
                            )
                            .await;
                        (id, detail)
                    }
                })
                .buffer_unordered(FANOUT)
                .collect()
                .await;

        for (id, detail) in fetched {
            let ids = detail
                .ok()
                .and_then(|d| {
                    d.imdb_id.map(|imdb_id| {
                        vec![ProviderRemoteId {
                            source: "imdb".to_owned(),
                            id: imdb_id,
                        }]
                    })
                })
                .unwrap_or_default();
            self.person_ids_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, ids.clone());
            ids_by_person.insert(id, ids);
        }
        ids_by_person
    }
    async fn base_season(&self, path: &str, lang: &str) -> Result<TmdbSeasonDetail, ProviderError> {
        self.pacer.acquire().await;
        self.get_json(
            path,
            &[
                ("language", lang),
                ("append_to_response", "videos,translations"),
            ],
        )
        .await
    }

    /// Fetch details with a specific request language tag. The detail request,
    /// base-language translation set, and per-language fallback fan-out all use
    /// this language context.
    async fn fetch_details_for_language(
        &self,
        provider_id: &str,
        request_language: &str,
        replacement: bool,
    ) -> Result<ProviderMetadata, ProviderError> {
        let (tmdb_id, media_type) =
            if let Some(id_str) = provider_id.strip_prefix(PROVIDER_ID_MOVIE_PREFIX) {
                (id_str, ProviderMediaType::Movie)
            } else if let Some(id_str) = provider_id.strip_prefix(PROVIDER_ID_TV_PREFIX) {
                (id_str, ProviderMediaType::Tv)
            } else {
                return Err(ProviderError::NotFound(provider_id.to_string()));
            };

        let base_language =
            mariner_types::normalize_language(request_language).unwrap_or_else(|| "en".to_owned());

        match media_type {
            ProviderMediaType::Movie => {
                // The rating call only needs the TMDb id, so it runs alongside
                // the details call; `append_to_response=credits` nests cast +
                // crew in the details response at no extra cost.
                let details_path = format!("movie/{tmdb_id}");
                let rating_path = format!("movie/{tmdb_id}/release_dates");
                let lang = request_language;
                let movie_params = &[
                    ("language", lang),
                    (
                        "append_to_response",
                        "credits,external_ids,videos,content_ratings,translations,alternative_titles",
                    ),
                ];
                let (detail, content_rating): (
                    Result<TmdbMovieDetail, ProviderError>,
                    Result<Option<String>, ProviderError>,
                ) = tokio::join!(
                    self.get_json(&details_path, movie_params),
                    self.fetch_movie_content_rating(&rating_path),
                );

                let detail = detail.map_err(|e| match e {
                    ProviderError::NotFound(_) => ProviderError::NotFound(provider_id.to_string()),
                    other => other,
                })?;

                super::verify_response_id(tmdb_id, detail.id, replacement)?;
                let content_rating = super::supplement(content_rating, replacement)?.flatten();
                let year = detail
                    .release_date
                    .as_ref()
                    .and_then(|d| d.split('-').next())
                    .and_then(|y| y.parse::<i64>().ok());

                let genres: Vec<ProviderGenre> = detail
                    .genres
                    .into_iter()
                    .map(|g| ProviderGenre {
                        provider_id: Some(g.id.to_string()),
                        name: g.name,
                        remote_ids: vec![],
                        canonical_key: tmdb_genre_key(g.id).map(str::to_owned),
                    })
                    .collect();

                let (mut cast, mut crew) = if let Some(credits) = detail.credits {
                    // One harvest per distinct person, not per credit row.
                    let person_ids: std::collections::HashSet<i64> = credits
                        .cast
                        .iter()
                        .map(|c| c.id)
                        .chain(credits.crew.iter().map(|c| c.id))
                        .collect();
                    let people_remote_ids = self.people_remote_ids(person_ids, lang).await;

                    let cast: Vec<ProviderCastMember> = credits
                        .cast
                        .into_iter()
                        .map(|c| ProviderCastMember {
                            provider_id: Some(c.id.to_string()),
                            name: c.name,
                            character: c.character,
                            order: c.order,
                            image_url: c.profile_path.map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
                            remote_ids: people_remote_ids.get(&c.id).cloned().unwrap_or_default(),

                            translations: vec![],
                        })
                        .collect();
                    let crew: Vec<ProviderCrewMember> = credits
                        .crew
                        .into_iter()
                        .map(|c| ProviderCrewMember {
                            provider_id: Some(c.id.to_string()),
                            name: c.name,
                            job: c.job,
                            image_url: c.profile_path.map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
                            remote_ids: people_remote_ids.get(&c.id).cloned().unwrap_or_default(),

                            translations: vec![],
                        })
                        .collect();
                    (cast, crew)
                } else {
                    (vec![], vec![])
                };

                let remote_ids: Vec<ProviderRemoteId> = detail
                    .external_ids
                    .as_ref()
                    .map(remote_ids_from_external)
                    .unwrap_or_default();

                let companies: Vec<ProviderCompany> = detail
                    .production_companies
                    .iter()
                    .filter_map(|c| {
                        c.name.as_ref().map(|name| ProviderCompany {
                            name: name.clone(),
                            provider_id: c.id.map(|id| id.to_string()),
                            slug: None,
                        })
                    })
                    .collect();

                let content_ratings: Vec<ProviderContentRating> = match &detail.content_ratings {
                    Some(resp) if !resp.results.is_empty() => resp
                        .results
                        .iter()
                        .filter_map(|r| {
                            r.rating.clone().map(|rating| ProviderContentRating {
                                rating,
                                country: r.iso_3166_1.clone(),
                            })
                        })
                        .collect(),
                    _ => content_rating
                        .clone()
                        .into_iter()
                        .map(|rating| ProviderContentRating {
                            rating,
                            country: Some("US".to_owned()),
                        })
                        .collect(),
                };

                let trailers: Vec<ProviderTrailer> = detail
                    .videos
                    .as_ref()
                    .map(|v| v.results.iter().filter_map(trailer_from_video).collect())
                    .unwrap_or_default();

                let mut translations = translations_from_tmdb(detail.translations.as_ref());
                if detail.translations.is_some() {
                    let localized_people = self
                        .fill_movie_translations_and_people(
                            tmdb_id,
                            &mut translations,
                            TmdbBaseText {
                                language: &base_language,
                                title: detail.title.as_deref(),
                                overview: detail.overview.as_deref(),
                                tagline: detail.tagline.as_deref(),
                                original_title: detail.original_title.as_deref(),
                                original_language: detail.original_language.as_deref(),
                            },
                            replacement,
                        )
                        .await?;
                    apply_person_name_translations(&mut cast, &mut crew, &localized_people);
                }
                let poster_url = Self::poster_url(detail.poster_path.as_deref());
                let backdrop_url = Self::poster_url(detail.backdrop_path.as_deref());
                let images = artwork_images(poster_url.as_deref(), backdrop_url.as_deref());

                Ok(ProviderMetadata {
                    provider_id: provider_id.to_string(),
                    title: detail.title.unwrap_or_default(),
                    year,
                    media_type: ProviderMediaType::Movie,
                    runtime: detail.runtime.map(|r| r as i64),
                    overview: detail.overview,
                    poster_url,
                    provider: "tmdb".to_string(),
                    release_date: detail.release_date,
                    vote_average: detail.vote_average,
                    vote_count: detail.vote_count.map(|c| c as i64),
                    score: detail.popularity,
                    content_rating,
                    genres,
                    cast,
                    crew,
                    seasons: vec![],
                    artist_credits: vec![],
                    remote_ids,
                    companies,
                    content_ratings,
                    status: detail.status,
                    original_language: detail.original_language,
                    original_country: detail.origin_country.first().cloned(),
                    franchise_id: detail
                        .belongs_to_collection
                        .and_then(|collection| collection.id)
                        .filter(|&id| id > 0)
                        .map(|id| id.to_string()),
                    tagline: detail.tagline,
                    budget: detail.budget,
                    revenue: detail.revenue,
                    trailers,
                    images,
                    translations,
                    alternate_titles: alternate_titles_from_tmdb(
                        detail.alternative_titles.as_ref(),
                    ),
                    title_language: Some(base_language.clone()),
                    original_title: detail.original_title,
                    ..Default::default()
                })
            }
            ProviderMediaType::Tv => {
                // Fire the details and content-ratings requests concurrently;
                // `append_to_response=credits` nests cast + crew in the details
                // response, so they cost no extra request.
                let details_path = format!("tv/{tmdb_id}");
                let rating_path = format!("tv/{tmdb_id}/content_ratings");
                let lang = request_language;
                let tv_params = &[
                    ("language", lang),
                    (
                        "append_to_response",
                        "credits,external_ids,videos,content_ratings,translations,alternative_titles",
                    ),
                ];
                let (detail, content_rating): (
                    Result<TmdbTvDetail, ProviderError>,
                    Result<Option<String>, ProviderError>,
                ) = tokio::join!(
                    self.get_json(&details_path, tv_params),
                    self.fetch_tv_content_rating(&rating_path),
                );

                let detail = detail.map_err(|e| match e {
                    ProviderError::NotFound(_) => ProviderError::NotFound(provider_id.to_string()),
                    other => other,
                })?;

                super::verify_response_id(tmdb_id, detail.id, replacement)?;
                let content_rating = super::supplement(content_rating, replacement)?.flatten();
                let year = detail
                    .first_air_date
                    .as_ref()
                    .and_then(|d| d.split('-').next())
                    .and_then(|y| y.parse::<i64>().ok());

                // Use the first entry of the runtimes array.
                let runtime = detail.episode_run_time.first().copied().map(|r| r as i64);

                let genres: Vec<ProviderGenre> = detail
                    .genres
                    .into_iter()
                    .map(|g| ProviderGenre {
                        provider_id: Some(g.id.to_string()),
                        name: g.name,
                        remote_ids: vec![],
                        canonical_key: tmdb_genre_key(g.id).map(str::to_owned),
                    })
                    .collect();

                let seasons: Vec<ProviderSeason> = {
                    let mut seasons: Vec<ProviderSeason> = Vec::new();
                    if replacement && detail.seasons.is_none() {
                        return Err(ProviderError::ProviderFailure(
                            "missing season inventory".into(),
                        ));
                    }
                    let mut inventory = crate::inventory::Inventory::new("tmdb");
                    for s in detail.seasons.unwrap_or_default() {
                        if replacement {
                            inventory.season(s.season_number, Some(&s.id.to_string()), &[])?;
                        }
                        let mut provider_season = ProviderSeason {
                            season_number: s.season_number,
                            episode_count: s.episode_count,
                            provider_id: Some(s.id.to_string()),
                            name: s.name,
                            poster_url: Self::poster_url(s.poster_path.as_deref()),
                            overview: s.overview,
                            air_date: s.air_date,
                            ..Default::default()
                        };
                        if replacement || s.season_number != 0 {
                            // TMDb has no all-episodes endpoint, so one
                            // `tv/{id}/season/{n}` call per season. Failures are
                            // WARNed so an episode-less season stays
                            // distinguishable from a failed one.
                            let path = format!("tv/{tmdb_id}/season/{}", s.season_number);
                            match self.base_season(&path, lang).await {
                                Ok(season_detail) => {
                                    super::verify_response_id(
                                        &s.id.to_string(),
                                        season_detail.id,
                                        replacement,
                                    )?;
                                    if replacement && season_detail.episodes.is_none() {
                                        return Err(ProviderError::ProviderFailure(
                                            "missing episode inventory".into(),
                                        ));
                                    }
                                    if replacement {
                                        for ep in season_detail.episodes.iter().flatten() {
                                            if ep
                                                .season_number
                                                .is_some_and(|n| n != s.season_number)
                                            {
                                                return Err(ProviderError::ProviderFailure(
                                                    "mismatched TMDb episode season".into(),
                                                ));
                                            }
                                            inventory.episode(
                                                s.season_number,
                                                Some(ep.episode_number),
                                                Some(&ep.id.to_string()),
                                                &[],
                                            )?;
                                        }
                                    }
                                    provider_season.episodes = season_detail
                                        .episodes
                                        .unwrap_or_default()
                                        .into_iter()
                                        .map(|e| ProviderEpisode {
                                            season_number: e
                                                .season_number
                                                .unwrap_or(s.season_number),
                                            episode_number: e.episode_number,
                                            name: e.name,
                                            overview: e.overview,
                                            air_date: e.air_date,
                                            still_url: e
                                                .still_path
                                                .map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
                                            runtime: e.runtime.map(|r| r as i64),
                                            vote_average: e.vote_average,
                                            vote_count: e.vote_count.map(|c| c as i64),
                                            provider_id: Some(e.id.to_string()),
                                            episode_type: e.episode_type,
                                            production_code: e.production_code,
                                            ..Default::default()
                                        })
                                        .collect();
                                    // Season-level trailers/videos — same shape
                                    // as the show/movie harvest.
                                    provider_season.trailers = season_detail
                                        .videos
                                        .as_ref()
                                        .map(|v| {
                                            v.results
                                                .iter()
                                                .filter_map(trailer_from_video)
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    provider_season.translations =
                                        translations_from_tmdb(season_detail.translations.as_ref())
                                            .into_iter()
                                            .map(|mut t| {
                                                if t.field == "title" {
                                                    t.field = "name".to_owned();
                                                }
                                                t
                                            })
                                            .collect();
                                    sanitize_translations(
                                        &mut provider_season.translations,
                                        TmdbBaseText {
                                            language: &base_language,
                                            title: provider_season.name.as_deref(),
                                            overview: provider_season.overview.as_deref(),
                                            tagline: None,
                                            original_title: None,
                                            original_language: None,
                                        },
                                    );
                                    if mariner_types::is_supported_metadata_language(&base_language)
                                    {
                                        set_translation(
                                            &mut provider_season.translations,
                                            &base_language,
                                            "name",
                                            provider_season.name.as_deref(),
                                        );
                                        set_translation(
                                            &mut provider_season.translations,
                                            &base_language,
                                            "overview",
                                            provider_season.overview.as_deref(),
                                        );
                                    }
                                    let base_episodes: std::collections::HashMap<
                                        i64,
                                        (Option<String>, Option<String>),
                                    > = provider_season
                                        .episodes
                                        .iter()
                                        .map(|ep| {
                                            (
                                                ep.episode_number,
                                                (ep.name.clone(), ep.overview.clone()),
                                            )
                                        })
                                        .collect();
                                    for ep in &mut provider_season.episodes {
                                        if mariner_types::is_supported_metadata_language(
                                            &base_language,
                                        ) {
                                            set_translation(
                                                &mut ep.translations,
                                                &base_language,
                                                "title",
                                                ep.name.as_deref(),
                                            );
                                            set_translation(
                                                &mut ep.translations,
                                                &base_language,
                                                "overview",
                                                ep.overview.as_deref(),
                                            );
                                        }
                                    }
                                    let base_season_name = provider_season.name.clone();
                                    let base_season_overview = provider_season.overview.clone();
                                    for language in mariner_types::SUPPORTED_METADATA_LANGUAGES
                                        .iter()
                                        .copied()
                                        .filter(|language| *language != base_language)
                                    {
                                        let tag = tmdb_language_tag(language);
                                        self.pacer.acquire().await;
                                        let Some(lang_detail) = super::supplement(
                                            self.get_json::<TmdbSeasonDetail>(
                                                &path,
                                                &[("language", tag.as_str())],
                                            )
                                            .await,
                                            replacement,
                                        )?
                                        else {
                                            continue;
                                        };
                                        super::verify_response_id(
                                            &s.id.to_string(),
                                            lang_detail.id,
                                            replacement,
                                        )?;
                                        let name = lang_detail.name.as_deref().filter(|value| {
                                            !is_base_fallback(
                                                value,
                                                base_season_name.as_deref(),
                                                language,
                                                &base_language,
                                            )
                                        });
                                        set_translation(
                                            &mut provider_season.translations,
                                            language,
                                            "name",
                                            name,
                                        );
                                        let overview =
                                            lang_detail.overview.as_deref().filter(|value| {
                                                !is_base_fallback(
                                                    value,
                                                    base_season_overview.as_deref(),
                                                    language,
                                                    &base_language,
                                                )
                                            });
                                        set_translation(
                                            &mut provider_season.translations,
                                            language,
                                            "overview",
                                            overview,
                                        );
                                        let mut localized_ids = std::collections::HashSet::new();
                                        for lang_ep in lang_detail.episodes.unwrap_or_default() {
                                            if replacement && !localized_ids.insert(lang_ep.id) {
                                                return Err(ProviderError::ProviderFailure(
                                                    "duplicate localized episode identity".into(),
                                                ));
                                            }
                                            let Some(ep) =
                                                provider_season.episodes.iter_mut().find(|ep| {
                                                    ep.episode_number == lang_ep.episode_number
                                                })
                                            else {
                                                if replacement {
                                                    return Err(ProviderError::ProviderFailure(
                                                        "unknown localized episode slot".into(),
                                                    ));
                                                }
                                                continue;
                                            };
                                            if replacement
                                                && (lang_ep
                                                    .season_number
                                                    .is_some_and(|n| n != ep.season_number)
                                                    || ep.provider_id.as_deref()
                                                        != Some(lang_ep.id.to_string().as_str()))
                                            {
                                                return Err(ProviderError::ProviderFailure(
                                                    "mismatched localized episode identity".into(),
                                                ));
                                            }
                                            let (base_name, base_overview) = base_episodes
                                                .get(&lang_ep.episode_number)
                                                .cloned()
                                                .unwrap_or((None, None));
                                            let title = lang_ep.name.as_deref().filter(|value| {
                                                !is_base_fallback(
                                                    value,
                                                    base_name.as_deref(),
                                                    language,
                                                    &base_language,
                                                )
                                            });
                                            set_translation(
                                                &mut ep.translations,
                                                language,
                                                "title",
                                                title,
                                            );
                                            let ep_overview =
                                                lang_ep.overview.as_deref().filter(|value| {
                                                    !is_base_fallback(
                                                        value,
                                                        base_overview.as_deref(),
                                                        language,
                                                        &base_language,
                                                    )
                                                });
                                            set_translation(
                                                &mut ep.translations,
                                                language,
                                                "overview",
                                                ep_overview,
                                            );
                                        }
                                    }
                                }
                                Err(e) if replacement => return Err(e),
                                Err(e) => {
                                    tracing::warn!(
                                        season = s.season_number,
                                        error = %e,
                                        "tmdb: per-season episode fetch failed — season kept without episodes"
                                    );
                                }
                            }
                        }
                        seasons.push(provider_season);
                    }
                    // Specials (season 0) cannot make up a short ordinary inventory.
                    if replacement {
                        let regular = seasons.iter().filter(|s| s.season_number > 0);
                        if detail
                            .number_of_seasons
                            .is_some_and(|count| regular.clone().count() < count)
                            || detail.number_of_episodes.is_some_and(|count| {
                                regular.map(|s| s.episodes.len()).sum::<usize>() < count
                            })
                        {
                            return Err(ProviderError::ProviderFailure(
                                "incomplete TMDb season inventory".into(),
                            ));
                        }
                    }
                    seasons
                };

                let (mut cast, mut crew) = if let Some(credits) = detail.credits {
                    // One harvest per distinct person, not per credit row.
                    let person_ids: std::collections::HashSet<i64> = credits
                        .cast
                        .iter()
                        .map(|c| c.id)
                        .chain(credits.crew.iter().map(|c| c.id))
                        .collect();
                    let people_remote_ids = self.people_remote_ids(person_ids, lang).await;

                    let cast: Vec<ProviderCastMember> = credits
                        .cast
                        .into_iter()
                        .map(|c| ProviderCastMember {
                            provider_id: Some(c.id.to_string()),
                            name: c.name,
                            character: c.character,
                            order: c.order,
                            image_url: c.profile_path.map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
                            remote_ids: people_remote_ids.get(&c.id).cloned().unwrap_or_default(),

                            translations: vec![],
                        })
                        .collect();
                    let crew: Vec<ProviderCrewMember> = credits
                        .crew
                        .into_iter()
                        .map(|c| ProviderCrewMember {
                            provider_id: Some(c.id.to_string()),
                            name: c.name,
                            job: c.job,
                            image_url: c.profile_path.map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
                            remote_ids: people_remote_ids.get(&c.id).cloned().unwrap_or_default(),

                            translations: vec![],
                        })
                        .collect();
                    (cast, crew)
                } else {
                    (vec![], vec![])
                };

                let remote_ids: Vec<ProviderRemoteId> = detail
                    .external_ids
                    .as_ref()
                    .map(remote_ids_from_external)
                    .unwrap_or_default();

                let companies: Vec<ProviderCompany> = detail
                    .production_companies
                    .iter()
                    .filter_map(|c| {
                        c.name.as_ref().map(|name| ProviderCompany {
                            name: name.clone(),
                            provider_id: c.id.map(|id| id.to_string()),
                            slug: None,
                        })
                    })
                    .collect();

                let networks: Vec<ProviderCompany> = detail
                    .networks
                    .iter()
                    .filter_map(|n| {
                        n.name.as_ref().map(|name| ProviderCompany {
                            name: name.clone(),
                            provider_id: n.id.map(|id| id.to_string()),
                            slug: None,
                        })
                    })
                    .collect();

                let content_ratings: Vec<ProviderContentRating> = match &detail.content_ratings {
                    Some(resp) if !resp.results.is_empty() => resp
                        .results
                        .iter()
                        .filter_map(|r| {
                            r.rating.clone().map(|rating| ProviderContentRating {
                                rating,
                                country: r.iso_3166_1.clone(),
                            })
                        })
                        .collect(),
                    _ => content_rating
                        .clone()
                        .into_iter()
                        .map(|rating| ProviderContentRating {
                            rating,
                            country: Some("US".to_owned()),
                        })
                        .collect(),
                };

                let trailers: Vec<ProviderTrailer> = detail
                    .videos
                    .as_ref()
                    .map(|v| v.results.iter().filter_map(trailer_from_video).collect())
                    .unwrap_or_default();

                let mut translations = translations_from_tmdb(detail.translations.as_ref());
                if detail.translations.is_some() {
                    let localized_people = self
                        .fill_tv_translations_and_people(
                            tmdb_id,
                            &mut translations,
                            TmdbBaseText {
                                language: &base_language,
                                title: detail.name.as_deref(),
                                overview: detail.overview.as_deref(),
                                tagline: detail.tagline.as_deref(),
                                original_title: detail.original_name.as_deref(),
                                original_language: detail.original_language.as_deref(),
                            },
                            replacement,
                        )
                        .await?;
                    apply_person_name_translations(&mut cast, &mut crew, &localized_people);
                }
                let poster_url = Self::poster_url(detail.poster_path.as_deref());
                let backdrop_url = Self::poster_url(detail.backdrop_path.as_deref());
                let images = artwork_images(poster_url.as_deref(), backdrop_url.as_deref());

                Ok(ProviderMetadata {
                    provider_id: provider_id.to_string(),
                    title: detail.name.unwrap_or_default(),
                    year,
                    media_type: ProviderMediaType::Tv,
                    runtime,
                    overview: detail.overview,
                    poster_url,
                    provider: "tmdb".to_string(),
                    release_date: detail.first_air_date.as_deref().map(str::to_owned),
                    vote_average: detail.vote_average,
                    vote_count: detail.vote_count.map(|c| c as i64),
                    score: detail.popularity,
                    content_rating,
                    genres,
                    cast,
                    crew,
                    seasons,
                    artist_credits: vec![],
                    remote_ids,
                    companies,
                    content_ratings,
                    networks,
                    status: detail.status,
                    original_language: detail.original_language,
                    original_country: detail.origin_country.first().cloned(),
                    tagline: detail.tagline,
                    first_aired: detail.first_air_date,
                    last_aired: detail.last_air_date,
                    average_runtime: detail.episode_run_time.first().copied().map(|r| r as i64),
                    trailers,
                    images,
                    translations,
                    alternate_titles: alternate_titles_from_tmdb(
                        detail.alternative_titles.as_ref(),
                    ),
                    title_language: Some(base_language.clone()),
                    original_title: detail.original_name,
                    ..Default::default()
                })
            }
            // Unreachable in practice (the prefix parse above only yields Movie
            // or Tv), but an explicit error beats a panic if a variant is added.
            _ => Err(ProviderError::ProviderFailure(
                "unsupported media type for TMDb details".into(),
            )),
        }
    }
}

#[async_trait]
impl MatchProvider for TmdbProvider {
    fn name(&self) -> &'static str {
        "tmdb"
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        Some(Self::rate_limit_config())
    }

    async fn search(
        &self,
        query: &str,
        media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        self.search_with_filters(query, media_type, "en", None)
            .await
    }

    async fn search_with_language(
        &self,
        query: &str,
        media_type: &LibraryType,
        language: &str,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        self.search_with_filters(query, media_type, language, None)
            .await
    }

    async fn search_with_filters(
        &self,
        query: &str,
        media_type: &LibraryType,
        language: &str,
        year: Option<i64>,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        // TMDb accepts a language query parameter on search; adapt the shared
        // ISO 639-1 base code to a BCP 47 tag. A parsed year is sent as TMDb's
        // dedicated year filter (not appended to the title query) so remakes
        // and date-less entries cannot outrank the right year.
        let spec = match media_type {
            LibraryType::Movie => TmdbSearchEndpoint {
                endpoint: "search/movie",
                prefix: PROVIDER_ID_MOVIE_PREFIX,
                provider_media_type: ProviderMediaType::Movie,
                year_param: "year",
            },
            LibraryType::Tv => TmdbSearchEndpoint {
                endpoint: "search/tv",
                prefix: PROVIDER_ID_TV_PREFIX,
                provider_media_type: ProviderMediaType::Tv,
                year_param: "first_air_date_year",
            },
            other => {
                return Err(ProviderError::ProviderFailure(format!(
                    "TMDb search does not support media type: {other:?}"
                )));
            }
        };
        let requested_tag = tmdb_language_tag(language);
        let requested_base = mariner_types::normalize_language(language)
            .unwrap_or_else(|| language.to_ascii_lowercase());
        let base_language = self.base_language();
        let mut primary_not_found = None;
        let primary = match self
            .search_in_language(&spec, query, &requested_tag, year)
            .await
        {
            Ok(results) => results,
            Err(ProviderError::NotFound(message)) => {
                primary_not_found = Some(message);
                Vec::new()
            }
            Err(ProviderError::RateLimited(error)) => {
                return Err(ProviderError::RateLimited(error));
            }
            Err(error) => return Err(error),
        };

        // A localized search can hide the English title of a foreign film (e.g.
        // an Arabic library searching an Egyptian movie by its English title),
        // leaving an untranslated obscure entry as the only exact-title match.
        // Merge the provider-base-language search as well, and let the candidate
        // title that matches the query drive selection so both entries compete
        // and ambiguity is flagged for review instead of auto-picking a wrong id.
        let secondary = if requested_base != base_language {
            let base_tag = tmdb_language_tag(&base_language);
            self.pacer.acquire().await;
            match self.search_in_language(&spec, query, &base_tag, year).await {
                Ok(results) => results,
                Err(ProviderError::RateLimited(error)) => {
                    return Err(ProviderError::RateLimited(error));
                }
                Err(_) => Vec::new(),
            }
        } else {
            Vec::new()
        };

        if primary.is_empty() && secondary.is_empty() {
            return Err(ProviderError::NotFound(
                primary_not_found.unwrap_or_else(|| query.to_string()),
            ));
        }
        let mut merged: Vec<(ProviderSearchResult, Vec<String>)> = Vec::new();
        for result in primary.into_iter().chain(secondary) {
            if let Some((existing, titles)) = merged
                .iter_mut()
                .find(|(existing, _)| existing.provider_id == result.provider_id)
            {
                if !result.title.trim().is_empty() && !titles.contains(&result.title) {
                    titles.push(result.title);
                }
                if existing.poster_url.is_none() {
                    existing.poster_url = result.poster_url;
                }
                if existing.year.is_none() {
                    existing.year = result.year;
                }
            } else {
                let title = result.title.clone();
                merged.push((result, vec![title]));
            }
        }
        let query_norm = crate::gateway::normalize_title(query);
        Ok(merged
            .into_iter()
            .map(|(mut result, titles)| {
                if let Some(title) = titles
                    .iter()
                    .find(|title| crate::gateway::normalize_title(title) == query_norm)
                {
                    result.title.clone_from(title);
                }
                result
            })
            .collect())
    }

    async fn fetch_alternate_titles(
        &self,
        provider_id: &str,
        _library_type: &LibraryType,
        _language: &str,
    ) -> Result<Vec<ProviderAlternateTitle>, ProviderError> {
        let (tmdb_id, endpoint) =
            if let Some(id) = provider_id.strip_prefix(PROVIDER_ID_MOVIE_PREFIX) {
                (id, "movie")
            } else if let Some(id) = provider_id.strip_prefix(PROVIDER_ID_TV_PREFIX) {
                (id, "tv")
            } else {
                return Ok(Vec::new());
            };
        let path = format!("{endpoint}/{tmdb_id}/alternative_titles");
        let mut out = match self.get_json::<TmdbAlternativeTitles>(&path, &[]).await {
            Ok(response) => alternate_titles_from_tmdb(Some(&response)),
            Err(ProviderError::NotFound(_)) => Vec::new(),
            Err(error) => return Err(error),
        };
        // Localized translation titles are also valid alternate titles for
        // matching (some TMDb titles only carry the English name in translations).
        let translations_path = format!("{endpoint}/{tmdb_id}/translations");
        match self
            .get_json::<TmdbTranslationsResponse>(&translations_path, &[])
            .await
        {
            Ok(response) => {
                for t in translations_from_tmdb(Some(&response)) {
                    if t.field == "title" && !t.value.trim().is_empty() {
                        out.push(ProviderAlternateTitle {
                            language: Some(t.language),
                            title: t.value,
                        });
                    }
                }
            }
            Err(ProviderError::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
        Ok(out)
    }

    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        self.fetch_details_for_language(provider_id, &self.language, false)
            .await
    }

    async fn fetch_details_with_language(
        &self,
        provider_id: &str,
        language: &str,
    ) -> Result<ProviderMetadata, ProviderError> {
        let tag = mariner_types::normalize_language(language)
            .map(|base| tmdb_language_tag(&base))
            .unwrap_or_else(|| self.language.clone());
        self.fetch_details_for_language(provider_id, &tag, false)
            .await
    }

    async fn fetch_replacement(
        &self,
        provider_id: &str,
        language: &str,
    ) -> Result<ProviderMetadata, ProviderError> {
        let tag = mariner_types::normalize_language(language)
            .map(|base| tmdb_language_tag(&base))
            .unwrap_or_else(|| self.language.clone());
        self.fetch_details_for_language(provider_id, &tag, true)
            .await
    }

    fn canonical_provider_id(&self, id: &str, library_type: &LibraryType) -> String {
        // A scoped id is unambiguous regardless of library type — pass it through.
        if id.starts_with(PROVIDER_ID_MOVIE_PREFIX) || id.starts_with(PROVIDER_ID_TV_PREFIX) {
            return id.to_owned();
        }
        match library_type {
            LibraryType::Movie => format!("{PROVIDER_ID_MOVIE_PREFIX}{id}"),
            LibraryType::Tv => format!("{PROVIDER_ID_TV_PREFIX}{id}"),
            _ => id.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path, query_param, query_param_is_missing};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn tmdb_genre_ids_map_to_canonical_keys() {
        assert_eq!(tmdb_genre_key(28), Some("action"));
        assert_eq!(tmdb_genre_key(53), Some("thriller"));
        assert_eq!(tmdb_genre_key(27), Some("horror"));
        assert_eq!(tmdb_genre_key(10765), Some("sci_fi_fantasy"));
        assert_eq!(tmdb_genre_key(999_999), None);
    }

    fn example_movie_search_body() -> serde_json::Value {
        serde_json::json!({
            "page": 1,
            "results": [{
                "adult": false,
                "backdrop_path": "/8ZTVqvKDQ8emSGUEMjsS4yHAwrp.jpg",
                "genre_ids": [28, 878, 12],
                "id": 27205,
                "original_language": "en",
                "original_title": "Example Title",
                "overview": "Cobb, a skilled thief who commits corporate espionage by infiltrating the subconscious of his targets is offered a chance to regain his old life.",
                "popularity": 85.312,
                "poster_path": "/oYuLEt3zVCKq57qu2F8dT7NIa6f.jpg",
                "release_date": "2010-07-15",
                "title": "Example Title",
                "video": false,
                "vote_average": 8.4,
                "vote_count": 35947
            }],
            "total_pages": 1,
            "total_results": 1
        })
    }

    fn example_tv_search_body() -> serde_json::Value {
        serde_json::json!({
            "page": 1,
            "results": [{
                "adult": false,
                "backdrop_path": "/bsNm9z2TJfe0WO3RedPGWQ8mG1X.jpg",
                "genre_ids": [18, 80],
                "id": 1396,
                "origin_country": ["US"],
                "original_language": "en",
                "original_name": "Example Title",
                "overview": "A high school chemistry teacher diagnosed with inoperable cancer turns to manufacturing and selling methamphetamine.",
                "popularity": 298.884,
                "poster_path": "/ggFHVNu6YYI5L9pCfOacjizRGt.jpg",
                "first_air_date": "2008-01-20",
                "name": "Example Title",
                "vote_average": 8.9,
                "vote_count": 11536
            }],
            "total_pages": 1,
            "total_results": 1
        })
    }

    fn example_movie_detail_body() -> serde_json::Value {
        serde_json::json!({
            "adult": false,
            "backdrop_path": "/8ZTVqvKDQ8emSGUEMjsS4yHAwrp.jpg",
            "budget": 160000000,
            "revenue": 829895144,
            "status": "Released",
            "tagline": "Your mind is the scene of the crime.",
            "genres": [
                {"id": 28, "name": "Action"},
                {"id": 878, "name": "Science Fiction"},
                {"id": 12, "name": "Adventure"}
            ],
            "id": 27205,
            "belongs_to_collection": {"id": 10},
            "original_language": "en",
            "origin_country": ["US"],
            "original_title": "Example Title",
            "overview": "Cobb, a skilled thief who commits corporate espionage by infiltrating the subconscious of his targets is offered a chance to regain his old life.",
            "popularity": 85.312,
            "poster_path": "/oYuLEt3zVCKq57qu2F8dT7NIa6f.jpg",
            "production_companies": [{"id": 923, "name": "Legendary Pictures"}],
            "release_date": "2010-07-15",
            "runtime": 148,
            "title": "Example Title",
            "vote_average": 8.4,
            "vote_count": 35947,
            "external_ids": {"imdb_id": "tt1375666", "wikidata_id": "Q25188"},
            "videos": {
                "results": [
                    {"name": "Example Title Trailer", "key": "YoHD9XEInc0", "site": "YouTube",
                     "type": "Trailer", "official": true, "id": "vid-1"}
                ]
            }
        })
    }

    fn example_tv_detail_body() -> serde_json::Value {
        serde_json::json!({
            "adult": false,
            "backdrop_path": "/bsNm9z2TJfe0WO3RedPGWQ8mG1X.jpg",
            "episode_run_time": [47, 45, 50],
            "first_air_date": "2008-01-20",
            "id": 1396,
            "name": "Example Title",
            "number_of_episodes": 62,
            "number_of_seasons": 5,
            "origin_country": ["US"],
            "original_language": "en",
            "original_name": "Example Title",
            "overview": "A high school chemistry teacher diagnosed with inoperable cancer turns to manufacturing and selling methamphetamine.",
            "popularity": 298.884,
            "poster_path": "/ggFHVNu6YYI5L9pCfOacjizRGt.jpg",
            "seasons": [
                {
                    "air_date": "2008-01-20",
                    "episode_count": 7,
                    "id": 3572,
                    "name": "Season 1",
                    "overview": "Walter White's transformation begins.",
                    "poster_path": "/1BP4xYv9ZG4ZVHkL7ocOziBbSYH.jpg",
                    "season_number": 1
                },
                {
                    "air_date": "2008-01-20",
                    "episode_count": 2,
                    "id": 999999,
                    "name": "Specials",
                    "overview": "Special features.",
                    "poster_path": null,
                    "season_number": 0
                }
            ],
            "status": "Ended",
            "type": "Scripted",
            "vote_average": 8.9,
            "vote_count": 11536
        })
    }

    fn empty_search_body() -> serde_json::Value {
        serde_json::json!({
            "page": 1,
            "results": [],
            "total_pages": 1,
            "total_results": 0
        })
    }

    fn example_title_release_dates_body() -> serde_json::Value {
        serde_json::json!({
            "id": 27205,
            "results": [
                {
                    "iso_3166_1": "US",
                    "release_dates": [
                        {
                            "certification": "PG-13",
                            "descriptors": [],
                            "iso_639_1": "",
                            "note": "",
                            "release_date": "2010-07-16",
                            "type": 3
                        }
                    ]
                }
            ]
        })
    }

    fn example_title_content_ratings_body() -> serde_json::Value {
        serde_json::json!({
            "id": 1396,
            "results": [
                {
                    "descriptors": [],
                    "iso_3166_1": "US",
                    "rating": "TV-MA"
                }
            ]
        })
    }

    fn example_title_season1_body() -> serde_json::Value {
        serde_json::json!({
            "_id": "5256c89f19c2956eff4f188f",
            "air_date": "2008-01-20",
            "episodes": [
                {
                    "air_date": "2008-01-20",
                    "episode_number": 1,
                    "id": 62085,
                    "name": "Pilot",
                    "overview": "Diagnosed with terminal cancer, quality-of-life turns.",
                    "production_code": "101",
                    "runtime": 58,
                    "season_number": 1,
                    "show_id": 1396,
                    "still_path": "/b5Hu0M0BvWblZfMfYgYR8keUuI.jpg",
                    "vote_average": 8.1,
                    "vote_count": 2799,
                    "episode_type": "series_premiere"
                },
                {
                    "air_date": "2008-01-27",
                    "episode_number": 2,
                    "id": 62086,
                    "name": "Cat's in the Bag...",
                    "overview": "A deadly encounter leaves Walt and Jesse...",
                    "production_code": "102",
                    "runtime": 48,
                    "season_number": 1,
                    "show_id": 1396,
                    "still_path": "/duoDJAA8mOoqvO9bdmCy7vXQYCu.jpg",
                    "vote_average": 8.2,
                    "vote_count": 2702,
                    "episode_type": "standard"
                }
            ],
            "name": "Season 1",
            "overview": "Walter White's transformation begins.",
            "season_number": 1,
            "videos": {
                "results": [
                    {
                        "id": "season-video-1",
                        "key": "SeasonOneTrailerKey",
                        "name": "Season 1 Trailer",
                        "official": true,
                        "site": "YouTube",
                        "type": "Trailer"
                    }
                ]
            }
        })
    }

    fn error_body(status_code: i32, message: &str) -> serde_json::Value {
        serde_json::json!({
            "status_code": status_code,
            "status_message": message
        })
    }

    /// Set up a mock server and a `TmdbProvider` pointed at it. The URI gets
    /// `/3` appended so `api_url("search/movie")` matches wiremock's path.
    async fn mock_setup() -> (MockServer, TmdbProvider) {
        let server = MockServer::start().await;
        let client = crate::http_client::build_test_http_client();
        let base = format!("{}/3", server.uri());
        let pacers = ProviderPacerRegistry::new();
        let provider = TmdbProvider::with_mock_base(
            MockBaseConfig {
                access_token: "test-token".into(),
                client,
                base_url: base,
                language: "en-US".into(),
            },
            &pacers,
        );
        (server, provider)
    }

    #[tokio::test]
    async fn base_seasons_including_zero_share_one_sliding_window() {
        use futures_util::poll;
        let server = MockServer::start().await;
        let pacers = ProviderPacerRegistry::new();
        let window = Duration::from_secs(1);
        let shared = pacers.register(
            "tmdb",
            &RateLimit {
                requests: 1,
                window,
                source: "test",
            },
        );
        let provider = TmdbProvider::with_mock_base(
            MockBaseConfig {
                access_token: "test".into(),
                client: crate::http_client::build_test_http_client(),
                base_url: format!("{}/3", server.uri()),
                language: "en".into(),
            },
            &pacers,
        );
        for n in [0, 1] {
            Mock::given(path(format!("/3/tv/1/season/{n}")))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(serde_json::json!({"id":n+10,"episodes":[]})),
                )
                .expect(1)
                .mount(&server)
                .await;
        }
        let specials = provider.base_season("tv/1/season/0", "en");
        let regular = provider.base_season("tv/1/season/1", "en");
        tokio::pin!(specials, regular);
        tokio::time::pause();
        assert!(poll!(&mut specials).is_pending());
        assert!(poll!(Box::pin(shared.acquire())).is_pending());
        assert!(poll!(&mut regular).is_pending());
        // Move beyond Tokio's millisecond timer granularity. The second
        // request consumes the new window before polling its HTTP response.
        tokio::time::advance(window + Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        assert!(poll!(&mut regular).is_pending());
        assert!(poll!(Box::pin(shared.acquire())).is_pending());
        tokio::time::resume();
        let (zero, one) = tokio::join!(specials, regular);
        assert_eq!(zero.unwrap().id, Some(10));
        assert_eq!(one.unwrap().id, Some(11));
    }

    #[tokio::test]
    async fn tmdb_shares_registry_pacer_with_gateway() {
        let pacers = ProviderPacerRegistry::new();
        let provider = TmdbProvider::with_mock_base(
            MockBaseConfig {
                access_token: "test-token".into(),
                client: crate::http_client::build_test_http_client(),
                base_url: "http://127.0.0.1:1/3".into(),
                language: "en-US".into(),
            },
            &pacers,
        );
        let provider_pacer = provider.pacer.clone();
        let gateway = crate::Gateway::new()
            .with_pacer_registry(pacers)
            .with_match_providers(LibraryType::Movie, vec![std::sync::Arc::new(provider)]);
        let gateway_pacer = gateway.pacer_for("tmdb").expect("gateway pacer registered");
        assert!(
            std::sync::Arc::ptr_eq(&provider_pacer, &gateway_pacer),
            "gateway and TMDb person harvest must share one limiter"
        );
    }

    #[tokio::test]
    async fn tmdb_canonical_provider_id_scopes_bare_ids_and_passes_through_scoped() {
        let (_, provider) = mock_setup().await;
        // Bare id is prefixed per library type.
        assert_eq!(
            provider.canonical_provider_id("12345", &LibraryType::Movie),
            "tmdb-movie-12345"
        );
        assert_eq!(
            provider.canonical_provider_id("12345", &LibraryType::Tv),
            "tmdb-tv-12345"
        );
        // Already-scoped ids pass through unchanged, regardless of library type.
        assert_eq!(
            provider.canonical_provider_id("tmdb-movie-12345", &LibraryType::Movie),
            "tmdb-movie-12345"
        );
        assert_eq!(
            provider.canonical_provider_id("tmdb-movie-12345", &LibraryType::Tv),
            "tmdb-movie-12345"
        );
        assert_eq!(
            provider.canonical_provider_id("tmdb-tv-99", &LibraryType::Movie),
            "tmdb-tv-99"
        );
        // Non-movie/tv library types fall back to identity (TMDb doesn't cover them).
        assert_eq!(
            provider.canonical_provider_id("12345", &LibraryType::Music),
            "12345"
        );
    }

    #[tokio::test]
    async fn tmdb_search_movie_returns_expected_results() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "Example Title"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("search should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tmdb-movie-27205");
        assert_eq!(results[0].title, "Example Title");
        assert_eq!(results[0].year, Some(2010));
        assert_eq!(results[0].media_type, ProviderMediaType::Movie);
        assert_eq!(
            results[0].poster_url.as_deref(),
            Some("https://image.tmdb.org/t/p/w342/oYuLEt3zVCKq57qu2F8dT7NIa6f.jpg")
        );
    }

    #[tokio::test]
    async fn tmdb_search_tv_returns_expected_results() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/tv"))
            .and(query_param("query", "Example Title"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_tv_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Example Title", &LibraryType::Tv)
            .await
            .expect("search should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tmdb-tv-1396");
        assert_eq!(results[0].title, "Example Title");
        assert_eq!(results[0].year, Some(2008));
        assert_eq!(results[0].media_type, ProviderMediaType::Tv);
        assert_eq!(
            results[0].poster_url.as_deref(),
            Some("https://image.tmdb.org/t/p/w342/ggFHVNu6YYI5L9pCfOacjizRGt.jpg")
        );
    }

    #[tokio::test]
    async fn tmdb_search_empty_results_for_unknown_query() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "xyznonexistent"))
            .respond_with(ResponseTemplate::new(200).set_body_json(empty_search_body()))
            .mount(&server)
            .await;

        let err = provider
            .search("xyznonexistent", &LibraryType::Movie)
            .await
            .expect_err("empty results should return NotFound");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg == "xyznonexistent"),
            "expected NotFound with query string, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tmdb_search_returns_not_found_for_404() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .respond_with(ResponseTemplate::new(404).set_body_json(error_body(
                34,
                "The resource you requested could not be found.",
            )))
            .mount(&server)
            .await;

        let err = provider
            .search("unknown", &LibraryType::Movie)
            .await
            .expect_err("should error on 404");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg.contains("404")),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tmdb_search_returns_invalid_credential_for_401() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .respond_with(
                ResponseTemplate::new(401).set_body_json(error_body(7, "Invalid API key")),
            )
            .mount(&server)
            .await;

        let err = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect_err("should error on 401");

        assert!(
            matches!(&err, ProviderError::InvalidCredentials(msg) if msg.contains("authentication")),
            "expected InvalidCredentials(auth), got {err:?}"
        );
    }

    /// The startup credential probe hits a cheap authenticated endpoint, so a
    /// 401 surfaces as InvalidCredentials and the service builder can disable
    /// the provider at boot instead of failing on the first enrichment.
    #[tokio::test]
    async fn tmdb_validate_credentials_rejects_bad_token() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/configuration"))
            .respond_with(
                ResponseTemplate::new(401).set_body_json(error_body(7, "Invalid API key")),
            )
            .mount(&server)
            .await;

        let err = provider
            .validate_credentials()
            .await
            .expect_err("bad token must fail the probe");
        assert!(
            matches!(&err, ProviderError::InvalidCredentials(_)),
            "expected InvalidCredentials, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tmdb_validate_credentials_accepts_valid_token() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "images": { "base_url": "http://image.tmdb.org/t/p/" }
            })))
            .mount(&server)
            .await;

        provider
            .validate_credentials()
            .await
            .expect("valid token must pass the probe");
    }

    #[tokio::test]
    async fn tmdb_search_returns_rate_limited_for_429() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .respond_with(ResponseTemplate::new(429))
            .mount(&server)
            .await;

        let err = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect_err("should error on 429");

        assert!(
            matches!(&err, ProviderError::RateLimited(msg) if msg.contains("rate limit")),
            "expected RateLimited(rate limit), got {err:?}"
        );
    }

    #[tokio::test]
    async fn tmdb_search_retries_429_then_succeeds() {
        let (server, provider) = mock_setup().await;

        // Two transient 429s, then the 429 mock expires and the success mock
        // answers the third attempt — the retry in `get_json` turns this into a
        // success instead of `RateLimited`.
        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "Example Title"))
            .respond_with(ResponseTemplate::new(429))
            .up_to_n_times(2)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "Example Title"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("429s must be retried transparently");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tmdb-movie-27205");
    }

    #[tokio::test]
    async fn tmdb_search_malformed_response_does_not_panic() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .respond_with(ResponseTemplate::new(200).set_body_string("not valid json at all"))
            .mount(&server)
            .await;

        let err = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect_err("should error on malformed response");

        assert!(
            matches!(&err, ProviderError::ProviderFailure(msg) if msg.contains("failed to parse")),
            "expected ProviderFailure(parse error), got {err:?}"
        );
    }

    #[tokio::test]
    async fn tmdb_fetch_details_movie_returns_full_metadata() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_detail_body()))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205/release_dates"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(example_title_release_dates_body()),
            )
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tmdb-movie-27205");
        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.franchise_id.as_deref(), Some("10"));
        assert_eq!(meta.year, Some(2010));
        assert_eq!(meta.media_type, ProviderMediaType::Movie);
        assert_eq!(meta.runtime, Some(148));
        assert_eq!(meta.content_rating.as_deref(), Some("PG-13"));
        assert!(meta.overview.as_ref().unwrap().contains("infiltrating"));
        assert_eq!(meta.release_date.as_deref(), Some("2010-07-15"));
        assert!((meta.vote_average.unwrap() - 8.4).abs() < 0.01);
        assert_eq!(meta.vote_count, Some(35947));
        assert_eq!(meta.provider, "tmdb");
        // Poster URL should be a full URL pointing at the original image.
        let poster = meta.poster_url.expect("poster_url should be present");
        assert!(poster.starts_with("https://image.tmdb.org/t/p/original"));
        assert!(poster.contains("oYuLEt3zVCKq57qu2F8dT7NIa6f"));

        // Both artwork variants come from the same detail payload.
        assert_eq!(
            meta.images,
            vec![
                crate::ProviderImage::new(
                    format!("{TMDB_IMAGE_BASE}/oYuLEt3zVCKq57qu2F8dT7NIa6f.jpg"),
                    "poster"
                ),
                crate::ProviderImage::new(
                    format!("{TMDB_IMAGE_BASE}/8ZTVqvKDQ8emSGUEMjsS4yHAwrp.jpg"),
                    "backdrop"
                ),
            ]
        );

        // external_ids → remote_ids, companies, tagline and budget all come from
        // the details payload, with no extra requests.
        assert_eq!(
            meta.remote_ids,
            vec![
                crate::ProviderRemoteId {
                    source: "imdb".to_owned(),
                    id: "tt1375666".to_owned(),
                },
                crate::ProviderRemoteId {
                    source: "wikidata".to_owned(),
                    id: "Q25188".to_owned(),
                },
            ]
        );
        assert_eq!(meta.companies.len(), 1);
        assert_eq!(meta.companies[0].name, "Legendary Pictures");
        assert_eq!(
            meta.tagline.as_deref(),
            Some("Your mind is the scene of the crime.")
        );
        assert_eq!(meta.budget, Some(160000000));
        assert_eq!(meta.status.as_deref(), Some("Released"));
        // Videos → trailers, with the URL resolved from key+site.
        assert_eq!(meta.trailers.len(), 1);
        assert_eq!(
            meta.trailers[0].url.as_deref(),
            Some("https://www.youtube.com/watch?v=YoHD9XEInc0")
        );
        assert_eq!(meta.trailers[0].kind.as_deref(), Some("Trailer"));
    }

    #[tokio::test]
    async fn tmdb_fetch_details_with_language_uses_per_call_language() {
        let (server, provider) = mock_setup().await;
        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .and(query_param("language", "ar-SA"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "title": "فيلم عربي",
                "release_date": "2010-01-01"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/3/movie/27205/release_dates"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "results": []
            })))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details_with_language("tmdb-movie-27205", "ar")
            .await
            .expect("fetch details with language");
        assert_eq!(meta.title, "فيلم عربي");
        assert_eq!(meta.title_language.as_deref(), Some("ar"));
    }

    #[tokio::test]
    async fn tmdb_fetch_details_tv_returns_full_metadata() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/tv/1396"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_tv_detail_body()))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/3/tv/1396/content_ratings"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(example_title_content_ratings_body()),
            )
            .mount(&server)
            .await;

        // Per-season fan-out — `tv/{id}/season/1` returns the episodes.
        Mock::given(method("GET"))
            .and(path("/3/tv/1396/season/1"))
            .and(query_param("language", "en-US"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_title_season1_body()))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-tv-1396")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tmdb-tv-1396");
        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.year, Some(2008));
        assert_eq!(meta.media_type, ProviderMediaType::Tv);
        assert_eq!(meta.content_rating.as_deref(), Some("TV-MA"));
        // First episode runtime from the array [47, 45, 50].
        assert_eq!(meta.runtime, Some(47));
        assert!(meta.overview.as_ref().unwrap().contains("chemistry"));
        assert_eq!(meta.release_date.as_deref(), Some("2008-01-20"));
        assert!((meta.vote_average.unwrap() - 8.9).abs() < 0.01);
        assert_eq!(meta.vote_count, Some(11536));
        assert_eq!(meta.provider, "tmdb");

        // Both artwork variants from the same payload.
        assert_eq!(
            meta.images,
            vec![
                crate::ProviderImage::new(
                    format!("{TMDB_IMAGE_BASE}/ggFHVNu6YYI5L9pCfOacjizRGt.jpg"),
                    "poster"
                ),
                crate::ProviderImage::new(
                    format!("{TMDB_IMAGE_BASE}/bsNm9z2TJfe0WO3RedPGWQ8mG1X.jpg"),
                    "backdrop"
                ),
            ]
        );

        // Season 1 carries its two episodes; the Specials season (0) is surfaced
        // with metadata but its episodes are not backfilled, matching the TVDb
        // mapper. Season ids are kept per provider.
        assert_eq!(meta.seasons.len(), 2, "season 1 + specials surfaced");
        let s1 = meta
            .seasons
            .iter()
            .find(|s| s.season_number == 1)
            .expect("season 1 present");
        assert_eq!(s1.provider_id.as_deref(), Some("3572"));
        assert_eq!(s1.name.as_deref(), Some("Season 1"));
        assert_eq!(s1.episodes.len(), 2, "season 1 episodes populated");
        assert_eq!(s1.episodes[0].name.as_deref(), Some("Pilot"));
        assert_eq!(s1.episodes[0].episode_number, 1);
        assert_eq!(s1.episodes[0].provider_id.as_deref(), Some("62085"));
        assert_eq!(s1.episodes[0].runtime, Some(58));
        assert_eq!(
            s1.episodes[0].episode_type.as_deref(),
            Some("series_premiere"),
            "TMDb episode_type is preserved distinct from finale_type"
        );
        assert_eq!(s1.episodes[1].name.as_deref(), Some("Cat's in the Bag..."));
        assert_eq!(s1.episodes[1].episode_number, 2);
        assert_eq!(
            s1.episodes[1].still_url.as_deref(),
            Some("https://image.tmdb.org/t/p/original/duoDJAA8mOoqvO9bdmCy7vXQYCu.jpg"),
            "still_path resolves to a full image URL"
        );
        let specials = meta
            .seasons
            .iter()
            .find(|s| s.season_number == 0)
            .expect("specials season surfaced");
        assert!(
            specials.episodes.is_empty(),
            "specials episodes not backfilled"
        );

        // Season trailers come from `append_to_response=videos` on the
        // per-season call.
        assert_eq!(s1.trailers.len(), 1, "season 1 trailer populated");
        assert_eq!(s1.trailers[0].name.as_deref(), Some("Season 1 Trailer"));
        assert_eq!(
            s1.trailers[0].url.as_deref(),
            Some("https://www.youtube.com/watch?v=SeasonOneTrailerKey")
        );
    }

    #[tokio::test]
    async fn tmdb_fetch_details_movie_without_release_dates_has_no_content_rating() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_detail_body()))
            .mount(&server)
            .await;

        // Release-dates endpoint returns an empty results list.
        Mock::given(method("GET"))
            .and(path("/3/movie/27205/release_dates"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"id": 27205, "results": []})),
            )
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.content_rating, None, "no ratings should map to None");
    }

    #[tokio::test]
    async fn tmdb_fetch_details_succeeds_when_release_dates_fails() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_detail_body()))
            .mount(&server)
            .await;

        // Release-dates endpoint errors — the details fetch must still succeed.
        Mock::given(method("GET"))
            .and(path("/3/movie/27205/release_dates"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details should succeed despite release-dates failure");

        assert_eq!(meta.title, "Example Title");
        assert_eq!(
            meta.content_rating, None,
            "failed ratings call maps to None"
        );
    }

    #[tokio::test]
    async fn replacement_rejects_mismatched_response_identity() {
        let (server, provider) = mock_setup().await;
        Mock::given(path("/3/movie/42"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_detail_body()))
            .mount(&server)
            .await;
        let error = provider
            .fetch_replacement("tmdb-movie-42", "en")
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("mismatched response id"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn replacement_rejects_wrong_localized_episode_identity() {
        let (server, provider) = mock_setup().await;
        let mut season = example_title_season1_body();
        season["id"] = serde_json::json!(3572);
        for (resource, body) in [
            ("/3/tv/1396", example_tv_detail_body()),
            (
                "/3/tv/1396/content_ratings",
                example_title_content_ratings_body(),
            ),
        ] {
            Mock::given(path(resource))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }
        Mock::given(path("/3/tv/1396/season/1"))
            .and(query_param("append_to_response", "videos,translations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&season))
            .mount(&server)
            .await;
        season["episodes"][0]["id"] = serde_json::json!(999);
        Mock::given(path("/3/tv/1396/season/1"))
            .and(query_param_is_missing("append_to_response"))
            .respond_with(ResponseTemplate::new(200).set_body_json(season))
            .expect(1)
            .mount(&server)
            .await;
        let error = provider
            .fetch_replacement("tmdb-tv-1396", "en")
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("mismatched localized episode"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn replacement_rejects_failed_season_fetch_that_a_scan_tolerates() {
        let (server, provider) = mock_setup().await;
        let mut detail = example_tv_detail_body();
        detail["number_of_seasons"] = serde_json::json!(1);
        detail["number_of_episodes"] = serde_json::json!(7);
        Mock::given(path("/3/tv/1396/content_ratings"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(example_title_content_ratings_body()),
            )
            .mount(&server)
            .await;
        Mock::given(path("/3/tv/1396/season/1"))
            .respond_with(ResponseTemplate::new(503))
            .expect(2)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/3/tv/1396"))
            .respond_with(ResponseTemplate::new(200).set_body_json(detail))
            .mount(&server)
            .await;
        let scan = provider.fetch_details("tmdb-tv-1396").await.unwrap();
        assert!(scan.seasons.iter().any(|s| s.episodes.is_empty()));
        assert!(
            provider
                .fetch_replacement("tmdb-tv-1396", "en")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn tmdb_fetch_details_tv_succeeds_when_content_ratings_fails() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/tv/1396"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_tv_detail_body()))
            .mount(&server)
            .await;

        // Content-ratings endpoint errors — the details fetch must still succeed.
        Mock::given(method("GET"))
            .and(path("/3/tv/1396/content_ratings"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-tv-1396")
            .await
            .expect("fetch_details should succeed despite content-ratings failure");

        assert_eq!(meta.title, "Example Title");
        assert_eq!(
            meta.content_rating, None,
            "failed ratings call maps to None"
        );
    }

    #[test]
    fn pick_certification_prefers_us_but_falls_back_when_us_has_none() {
        let results = vec![
            TmdbReleaseDatesResult {
                // US entry present but carries no certifications.
                iso_3166_1: Some("US".to_owned()),
                release_dates: vec![],
            },
            TmdbReleaseDatesResult {
                iso_3166_1: Some("GB".to_owned()),
                release_dates: vec![TmdbReleaseDateEntry {
                    certification: Some("PG".to_owned()),
                }],
            },
        ];

        assert_eq!(
            TmdbProvider::pick_certification(&results).as_deref(),
            Some("PG"),
            "empty US entry must not block the fallback to other entries"
        );
    }

    #[test]
    fn pick_certification_returns_none_when_no_certifications_exist() {
        assert_eq!(TmdbProvider::pick_certification(&[]), None);
        assert_eq!(
            TmdbProvider::pick_certification(&[TmdbReleaseDatesResult {
                iso_3166_1: Some("US".to_owned()),
                release_dates: vec![TmdbReleaseDateEntry {
                    certification: None
                }],
            }]),
            None,
            "entries without certifications must map to None"
        );
    }

    #[test]
    fn pick_tv_rating_prefers_us_but_falls_back_when_us_has_none() {
        let results = vec![
            TmdbContentRatingEntry {
                iso_3166_1: Some("US".to_owned()),
                rating: None,
            },
            TmdbContentRatingEntry {
                iso_3166_1: Some("GB".to_owned()),
                rating: Some("15".to_owned()),
            },
        ];

        assert_eq!(
            TmdbProvider::pick_tv_rating(&results).as_deref(),
            Some("15"),
            "empty US entry must not block the fallback to other entries"
        );
    }

    #[tokio::test]
    async fn tmdb_fetch_details_returns_not_found_for_unknown_id() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/99999999"))
            .respond_with(ResponseTemplate::new(404).set_body_json(error_body(34, "not found")))
            .mount(&server)
            .await;

        let err = provider
            .fetch_details("tmdb-movie-99999999")
            .await
            .expect_err("should error on unknown ID");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg == "tmdb-movie-99999999"),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tmdb_fetch_details_returns_not_found_for_malformed_provider_id() {
        let (_, provider) = mock_setup().await;

        // An unrecognised prefix — no HTTP request should be made.
        let err = provider
            .fetch_details("not-a-tmdb-id")
            .await
            .expect_err("should error on unknown prefix");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg == "not-a-tmdb-id"),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tmdb_fetch_details_movie_harvests_people_remote_ids() {
        let (server, provider) = mock_setup().await;

        // Person id 1 appears twice to prove the dedupe (one `/person/{id}` call
        // each).
        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "title": "Example Title",
                "release_date": "2010-07-15",
                "genres": [{"id": 28, "name": "Action"}],
                "credits": {
                    "cast": [
                        {"id": 1, "name": "Leonardo DiCaprio", "character": "Cobb", "order": 0},
                        {"id": 2, "name": "Joseph Gordon-Levitt", "character": "Arthur", "order": 1},
                        {"id": 1, "name": "Leonardo DiCaprio", "character": "Cobb", "order": 0}
                    ],
                    "crew": [
                        {"id": 3, "name": "Christopher Nolan", "job": "Director"}
                    ]
                }
            })))
            .mount(&server)
            .await;

        // Person details carry the IMDb bridge for some people, not all.
        Mock::given(method("GET"))
            .and(path("/3/person/1"))
            .and(header("Authorization", "Bearer test-token"))
            .and(query_param("language", "en-US"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": 1,
                "imdb_id": "tt0000111"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/3/person/3"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": 3,
                "imdb_id": "tt0000333"
            })))
            .mount(&server)
            .await;
        // Person 2 is NOT mocked → its ids stay empty, no error.
        let meta = provider
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.cast.len(), 3);
        assert_eq!(
            meta.cast[0].remote_ids,
            vec![crate::ProviderRemoteId {
                source: "imdb".to_owned(),
                id: "tt0000111".to_owned(),
            }]
        );
        // Duplicate person id 1 got the same harvest; unmocked person 2 empty.
        assert_eq!(meta.cast[2].remote_ids, meta.cast[0].remote_ids);
        assert!(meta.cast[1].remote_ids.is_empty());
        assert_eq!(meta.crew.len(), 1);
        assert_eq!(
            meta.crew[0].remote_ids,
            vec![crate::ProviderRemoteId {
                source: "imdb".to_owned(),
                id: "tt0000333".to_owned(),
            }]
        );
        assert_eq!(meta.genres.len(), 1);
        assert!(meta.genres[0].remote_ids.is_empty());
    }

    #[tokio::test]
    async fn tmdb_person_harvest_is_concurrent_not_serial() {
        let (server, provider) = mock_setup().await;

        // A large cast where every person endpoint sleeps 250ms: the bounded
        // fan-out must finish in ~2 rounds (~500ms). The generous 2.5s bound
        // keeps slow CI from flaking while still failing a serial regression.
        let cast: Vec<serde_json::Value> = (0..16)
            .map(|i| {
                serde_json::json!({
                    "id": i,
                    "name": format!("Person {i}"),
                    "character": "Role",
                    "order": i
                })
            })
            .collect();
        Mock::given(method("GET"))
            .and(path("/3/movie/999999"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "title": "Ensemble",
                "release_date": "2020-01-01",
                "genres": [],
                "credits": {"cast": cast, "crew": []}
            })))
            .mount(&server)
            .await;
        for i in 0..16 {
            Mock::given(method("GET"))
                .and(path(format!("/3/person/{i}")))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_delay(Duration::from_millis(250))
                        .set_body_json(serde_json::json!({
                            "id": i,
                            "imdb_id": format!("tt0000{i:04}")
                        })),
                )
                .mount(&server)
                .await;
        }

        let start = std::time::Instant::now();
        let meta = provider
            .fetch_details("tmdb-movie-999999")
            .await
            .expect("fetch_details should succeed");
        let elapsed = start.elapsed();

        assert_eq!(meta.cast.len(), 16);
        assert_eq!(meta.cast[0].remote_ids[0].id, "tt00000000");
        assert_eq!(meta.cast[15].remote_ids[0].id, "tt00000015");
        assert!(
            elapsed < Duration::from_millis(2500),
            "16 person fetches at 250ms each must run concurrently (bounded fan-out) — serial would take ~4s, took {elapsed:?}"
        );
    }

    #[tokio::test]
    async fn tmdb_search_through_trait_object_works() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "Example Title"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_search_body()))
            .mount(&server)
            .await;

        let trait_obj: Box<dyn MatchProvider> = Box::new(provider);

        let results = trait_obj
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("search through trait object should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Example Title");
        assert_eq!(results[0].provider_id, "tmdb-movie-27205");
    }

    #[tokio::test]
    async fn tmdb_fetch_details_through_trait_object_works() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_detail_body()))
            .mount(&server)
            .await;

        let trait_obj: Box<dyn MatchProvider> = Box::new(provider);

        let meta = trait_obj
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details through trait object should succeed");

        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.year, Some(2010));
    }
    #[test]
    fn parses_tmdb_translations_and_alternative_titles_for_supported_languages() {
        let tr: TmdbTranslationsResponse = serde_json::from_value(serde_json::json!({
            "translations": [
                {"iso_639_1": "ar", "data": {"name": "صراع العروش", "overview": "نظرة عامة"}},
                {"iso_639_1": "ja", "data": {"name": "ゲーム・オブ・スローンズ"}}
            ]
        }))
        .expect("translations");
        let out = translations_from_tmdb(Some(&tr));
        assert!(
            out.iter()
                .any(|t| t.language == "ar" && t.field == "title" && t.value == "صراع العروش")
        );
        assert!(
            !out.iter().any(|t| t.language == "ja"),
            "unsupported languages are not stored"
        );

        let alts: TmdbAlternativeTitles = serde_json::from_value(serde_json::json!({
            "results": [
                {"iso_3166_1": "SA", "title": "صراع العروش"},
                {"iso_3166_1": "XX", "title": "Unknown"}
            ]
        }))
        .expect("alts");
        let out = alternate_titles_from_tmdb(Some(&alts));
        assert!(
            out.iter()
                .any(|a| a.title == "صراع العروش" && a.language.as_deref() == Some("ar"))
        );
        assert!(!out.iter().any(|a| a.title == "Unknown"));
    }
    #[tokio::test]
    async fn tmdb_fetches_missing_localized_title_from_details_when_translation_title_is_empty() {
        let (server, provider) = mock_setup().await;
        Mock::given(method("GET"))
            .and(path("/3/movie/171127"))
            .and(query_param("language", "en-US"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": 171127,
                "title": "Over My Dead Body",
                "original_title": "على جثتي",
                "original_language": "ar",
                "overview": "English overview",
                "translations": {
                    "translations": [{
                        "iso_639_1": "ar",
                        "data": {
                            "title": "",
                            "overview": "Arabic overview"
                        }
                    }]
                }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/3/movie/171127"))
            .and(query_param("language", "ar-SA"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": 171127,
                "title": "على جثتي",
                "overview": "Arabic overview"
            })))
            .mount(&server)
            .await;
        // A language without a real translation falls back to the original
        // title on TMDb; it must not be stored under that language tag.
        Mock::given(method("GET"))
            .and(path("/3/movie/171127"))
            .and(query_param("language", "fr-FR"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": 171127,
                "title": "على جثتي",
                "overview": "English overview"
            })))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-movie-171127")
            .await
            .expect("fetch details");
        assert!(
            meta.translations
                .iter()
                .any(|t| t.language == "ar" && t.field == "title" && t.value == "على جثتي"),
            "Arabic title missing from translations payload is filled via localized details"
        );
        assert!(
            !meta
                .translations
                .iter()
                .any(|t| t.language == "fr" && t.field == "title"),
            "original-title fallback must not be stored as a French translation"
        );
    }
    #[tokio::test]
    async fn tmdb_search_with_year_falls_back_to_unfiltered_when_empty() {
        let (server, provider) = mock_setup().await;
        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "Example Title"))
            .and(query_param("year", "2020"))
            .and(query_param("language", "en-US"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "results": []
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "Example Title"))
            .and(query_param_is_missing("year"))
            .and(query_param("language", "en-US"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "results": [{
                    "id": 42,
                    "title": "Example Title",
                    "release_date": "2021-01-01"
                }]
            })))
            .mount(&server)
            .await;

        let results = provider
            .search_with_filters("Example Title", &LibraryType::Movie, "en", Some(2020))
            .await
            .expect("search");
        assert_eq!(results[0].year, Some(2021));
    }

    #[tokio::test]
    async fn tmdb_localized_search_merges_english_base_titles_to_avoid_false_match() {
        let (server, provider) = mock_setup().await;
        // An Arabic-language search hides the English title of the Egyptian
        // film (المصلحة -> "The Deal") while the obscure German short keeps its
        // English title. The base-language merge exposes both "The Deal" titles
        // so the gateway treats them as ambiguous instead of picking the short.
        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "The Deal"))
            .and(query_param("year", "2012"))
            .and(query_param("language", "ar-SA"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "results": [
                    {
                        "id": 1340741,
                        "title": "The Deal",
                        "release_date": "2012-09-15",
                        "poster_path": null
                    },
                    {
                        "id": 117416,
                        "title": "المصلحة",
                        "release_date": "2012-05-14",
                        "poster_path": "/ar.jpg"
                    }
                ]
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "The Deal"))
            .and(query_param("year", "2012"))
            .and(query_param("language", "en-US"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "results": [
                    {
                        "id": 117416,
                        "title": "The Deal",
                        "release_date": "2012-05-14",
                        "poster_path": "/en.jpg"
                    },
                    {
                        "id": 1340741,
                        "title": "The Deal",
                        "release_date": "2012-09-15",
                        "poster_path": null
                    }
                ]
            })))
            .mount(&server)
            .await;

        let results = provider
            .search_with_filters("The Deal", &LibraryType::Movie, "ar", Some(2012))
            .await
            .expect("search");
        assert_eq!(results.len(), 2);
        assert!(
            results.iter().all(|r| r.title == "The Deal"),
            "both candidates should expose the query-matching title: {results:?}"
        );
    }

    #[tokio::test]
    async fn tmdb_search_forwards_year_filter_and_tv_translations_fill_episodes_and_cast() {
        let (server, provider) = mock_setup().await;
        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "For Rent"))
            .and(query_param("year", "2021"))
            .and(query_param("language", "ar-SA"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "results": [{
                    "id": 835627,
                    "title": "للإيجار",
                    "release_date": "2021-05-26"
                }]
            })))
            .mount(&server)
            .await;
        let results = provider
            .search_with_filters("For Rent", &LibraryType::Movie, "ar", Some(2021))
            .await
            .expect("search");
        assert_eq!(results[0].provider_id, "tmdb-movie-835627");

        // Minimal TV payload with translations + credits; the localized
        // non-base detail and season calls fill Arabic titles, episode names,
        // and cast names.
        Mock::given(method("GET"))
            .and(path("/3/tv/700"))
            .and(query_param("language", "en-US"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": 700,
                "name": "Show",
                "original_name": "عرض",
                "original_language": "ar",
                "overview": "English overview",
                "translations": {
                    "translations": [{
                        "iso_639_1": "ar",
                        "data": {"name": "عرض", "overview": "نظرة"}
                    }]
                },
                "seasons": [{
                    "id": 11,
                    "season_number": 1,
                    "name": "Season 1",
                    "overview": "English season"
                }],
                "credits": {
                    "cast": [{
                        "id": 42,
                        "name": "Salloum Haddad",
                        "character": "Lead",
                        "order": 0
                    }],
                    "crew": []
                }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/3/tv/700"))
            .and(query_param("language", "ar-SA"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": 700,
                "name": "عرض",
                "overview": "نظرة",
                "credits": {
                    "cast": [{
                        "id": 42,
                        "name": "سلوم حداد",
                        "character": "Lead",
                        "order": 0
                    }],
                    "crew": []
                }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/3/tv/700/season/1"))
            .and(query_param("language", "en-US"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "name": "Season 1",
                "overview": "English season",
                "translations": {
                    "translations": [
                        {"iso_639_1": "ar", "data": {"name": "Season 1", "overview": "English season"}},
                        {"iso_639_1": "fr", "data": {"name": "Season 1"}}
                    ]
                },
                "episodes": [{
                    "id": 10,
                    "episode_number": 1,
                    "season_number": 1,
                    "name": "Episode 1",
                    "overview": "English episode"
                }]
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/3/tv/700/season/1"))
            .and(query_param("language", "ar-SA"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "name": "الموسم الأول",
                "overview": "الموسم الأول نظرة",
                "episodes": [{
                    "id": 10,
                    "episode_number": 1,
                    "season_number": 1,
                    "name": "الحلقة الأولى",
                    "overview": "نظرة الحلقة"
                }]
            })))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-tv-700")
            .await
            .expect("fetch tv details");
        assert!(
            meta.translations
                .iter()
                .any(|t| t.language == "ar" && t.field == "title" && t.value == "عرض")
        );
        assert!(
            meta.cast[0]
                .translations
                .iter()
                .any(|t| t.language == "ar" && t.value == "سلوم حداد")
        );
        let season = &meta.seasons[0];
        assert!(
            season
                .translations
                .iter()
                .any(|t| t.language == "ar" && t.field == "name" && t.value == "الموسم الأول"),
            "localized season detail must override the payload's English fallback"
        );
        assert!(
            !season
                .translations
                .iter()
                .any(|t| t.language == "fr" && t.field == "name"),
            "an untranslated season name must not be stored as a French translation"
        );
        let episode = &season.episodes[0];
        assert!(
            episode
                .translations
                .iter()
                .any(|t| t.language == "ar" && t.field == "title" && t.value == "الحلقة الأولى")
        );
        assert!(
            episode
                .translations
                .iter()
                .any(|t| t.language == "ar" && t.field == "overview" && t.value == "نظرة الحلقة")
        );
    }
}
