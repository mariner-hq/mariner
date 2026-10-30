//! TVDb v4 metadata provider.
//!
//! Implements [`MatchProvider`] against the TVDb v4 API.
//!
//! # Authentication
//!
//! Unlike TMDb's static bearer token, TVDb requires an explicit login step:
//!
//! 1. `POST /login` with `{"apikey": "<your-api-key>"}`.
//! 2. Returns `{"data": {"token": "<jwt>"}, "status": "success"}`.
//! 3. The JWT is a bearer token valid for **1 month**.
//! 4. Subsequent requests use `Authorization: Bearer <token>`.
//!
//! If a 401 response is received (expired or invalid token), the provider
//! automatically re-logins and retries the request once. This is transparent
//! to the caller.
//!
//! Source: <https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml>
//!
//! # Endpoints used
//!
//! | Operation | Endpoint |
//! |---|---|
//! | Login (get token) | `POST /login` |
//! | Search movies & series | `GET /search?query={query}&type={type}` |
//! | Movie details | `GET /movies/{id}/extended` |
//! | Series details | `GET /series/{id}/extended` |
//!
//! Content ratings (`contentRatings`) are only present on the **extended**
//! movie/series records, so details fetches use those endpoints.
//! Source: <https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml>

use async_trait::async_trait;
use futures_util::stream::{self, StreamExt};
use reqwest::StatusCode;
use serde::Deserialize;
use std::sync::Mutex;

use crate::error::ProviderError;
use crate::http_client::{build_http_client, HttpClient};
use crate::traits::{MatchProvider, RateLimit};
use crate::types::{
    ProviderCastMember, ProviderCompany, ProviderContentRating, ProviderEpisode, ProviderGenre,
    ProviderImage, ProviderMediaType, ProviderMetadata, ProviderRemoteId, ProviderSearchHit,
    ProviderSearchResult, ProviderSeason, ProviderTrailer,
};
use mariner_types::LibraryType;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Base URL for the TVDb v4 API.
const TVDB_API_BASE: &str = "https://api4.thetvdb.com/v4";

/// Artwork CDN — the v4 API's `image` values are relative to this host
/// (e.g. `/banners/...`); see [`TvdbProvider::absolutize_image_url`].
const TVDB_ARTWORK_BASE: &str = "https://artworks.thetvdb.com";

/// Prefix for movie-type provider IDs stored internally.
///
/// Example: `tvdb-movie-12345` represents a TVDb movie ID.
const PROVIDER_ID_MOVIE_PREFIX: &str = "tvdb-movie-";

/// Prefix for TV-type provider IDs stored internally.
///
/// Example: `tvdb-tv-67890` represents a TVDb series ID.
const PROVIDER_ID_TV_PREFIX: &str = "tvdb-tv-";

// ---------------------------------------------------------------------------
// TVDb response types
// ---------------------------------------------------------------------------

/// Response body from `POST /login`.
#[derive(Debug, Deserialize)]
struct TvdbLoginResponse {
    data: TvdbLoginData,
}

#[derive(Debug, Deserialize)]
struct TvdbLoginData {
    token: String,
}

/// Top-level response wrapper for TVDb v4 endpoints.
///
/// Most TVDb v4 endpoints return `{"data":..., "status": "..."}`.
#[derive(Debug, Deserialize)]
struct TvdbApiResponse<T> {
    data: Option<T>,
    #[allow(dead_code)]
    status: Option<String>,
}

/// Deserialize an explicitly-`null` JSON value as `T::default`.
///
/// `#[serde(default)]` only covers a MISSING field; TVDb returns
/// `"contentRatings": null` on some records (e.g. `movies/{id}/extended`),
/// which fails to deserialize into `Vec` ("invalid type: null, expected a
/// sequence") and aborts the whole detail fetch (Issue 7).
fn deserialize_null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + serde::Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// A single search result from `GET /search`.
#[derive(Debug, Deserialize)]
struct TvdbSearchResult {
    /// The TVDb entity ID as a string.
    #[serde(default)]
    tvdb_id: Option<String>,
    /// The TVDb entity ID as a number (fallback for some response shapes).
    #[serde(default)]
    id: Option<String>,
    /// Display name (movie title or series name).
    #[serde(default)]
    name: Option<String>,
    /// The entity type: "movie", "series", etc.
    #[serde(rename = "type")]
    #[allow(dead_code)]
    entity_type: Option<String>,
    /// Release or first air year.
    #[serde(default)]
    year: Option<String>,
    /// Poster image URL.
    #[serde(default)]
    image_url: Option<String>,
    /// Short synopsis.
    #[serde(default)]
    overview: Option<String>,
}

/// A content rating entry from the extended movie/series records.
///
/// TVDb returns one entry per country (`country` field); the country-code
/// format is not verified, so v1 stores the first non-empty `name` verbatim
/// with no region preference.
/// Source: <https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml>
#[derive(Debug, Deserialize)]
struct TvdbContentRating {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    country: Option<String>,
}

/// A genre entry from the extended movie/series records.
///
/// TVDb returns `GenreBaseRecord`: `{ id: i64, name: String, slug: String }`.
/// Source: <https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml>
#[derive(Debug, Deserialize)]
struct TvdbGenre {
    id: i64,
    name: String,
    #[serde(default)]
    #[allow(dead_code)]
    slug: Option<String>,
}

/// A character/cast entry from the extended movie/series records.
///
/// TVDb returns `Character`: `{ peopleId, personName, name, sort, image, peopleType }`.
/// Source: <https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml>
#[derive(Debug, Deserialize)]
struct TvdbCharacter {
    #[serde(rename = "peopleId", default)]
    people_id: Option<i64>,
    #[serde(rename = "personName", default)]
    person_name: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    sort: Option<i64>,
    #[serde(default)]
    image: Option<String>,
}

/// A season entry from the extended series record.
///
/// TVDb returns `SeasonBaseRecord`: `{ id, name, number, image, seriesId, type, year }`.
/// Source: <https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml>
#[derive(Debug, Deserialize)]
struct TvdbSeason {
    id: i64,
    #[serde(default)]
    name: Option<String>,
    number: i64,
    #[serde(default)]
    image: Option<String>,
}

/// Extended season detail from `GET /seasons/{id}/extended`.
///
/// Season-level trailers are NOT in the series-extended `seasons[]` array
/// (those are base records); they require this per-season call.
#[derive(Debug, Deserialize)]
struct TvdbSeasonExtendedDetail {
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    trailers: Vec<TvdbTrailer>,
}

/// Extended person detail from `GET /people/{id}/extended`.
///
/// The series/movie-extended `characters[]` array only carries `peopleId`
/// (TVDb's own people id); the IMDb bridge lives on this per-person record's
/// `remoteIds[]` (e.g. `sourceName: "IMDB"`, `id: "tt0000111"`).
#[derive(Debug, Deserialize)]
struct TvdbPeopleExtendedDetail {
    #[serde(
        rename = "remoteIds",
        default,
        deserialize_with = "deserialize_null_as_default"
    )]
    remote_ids: Vec<TvdbRemoteId>,
}

/// Movie detail from `GET /movies/{id}/extended` (extended record).
#[derive(Debug, Deserialize)]
struct TvdbMovieExtendedDetail {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    year: Option<String>,
    #[serde(default)]
    runtime: Option<i32>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    #[allow(dead_code)] // documents the API shape; never surfaced (Issue 13)
    score: Option<f64>,
    #[serde(
        rename = "contentRatings",
        default,
        deserialize_with = "deserialize_null_as_default"
    )]
    content_ratings: Vec<TvdbContentRating>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    genres: Vec<TvdbGenre>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    characters: Vec<TvdbCharacter>,
}

/// Series detail from `GET /series/{id}/extended` (extended record).
///
/// Episodes are only populated when the request includes `?meta=episodes`.
#[derive(Debug, Deserialize)]
struct TvdbSeriesExtendedDetail {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    year: Option<String>,
    /// First air date (ISO 8601).
    #[serde(rename = "firstAired", default)]
    first_aired: Option<String>,
    /// Average episode runtime in minutes.
    #[serde(rename = "averageRuntime", default)]
    average_runtime: Option<i32>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    score: Option<f64>,
    #[serde(
        rename = "contentRatings",
        default,
        deserialize_with = "deserialize_null_as_default"
    )]
    content_ratings: Vec<TvdbContentRating>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    genres: Vec<TvdbGenre>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    characters: Vec<TvdbCharacter>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    seasons: Vec<TvdbSeason>,
    #[serde(
        rename = "episodes",
        default,
        deserialize_with = "deserialize_null_as_default"
    )]
    episodes: Vec<TvdbEpisode>,
    #[serde(
        rename = "remoteIds",
        default,
        deserialize_with = "deserialize_null_as_default"
    )]
    remote_ids: Vec<TvdbRemoteId>,
    #[serde(default)]
    slug: Option<String>,
    #[serde(rename = "lastAired", default)]
    last_aired: Option<String>,
    #[serde(rename = "nextAired", default)]
    next_aired: Option<String>,
    #[serde(rename = "originalCountry", default)]
    original_country: Option<String>,
    #[serde(rename = "originalLanguage", default)]
    original_language: Option<String>,
    #[serde(rename = "originalNetwork", default)]
    original_network: Option<TvdbCompany>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    companies: Vec<TvdbCompany>,
    #[serde(default)]
    status: Option<TvdbStatus>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    trailers: Vec<TvdbTrailer>,
}

/// An episode from `GET /series/{id}/extended?meta=episodes`.
#[derive(Debug, Deserialize)]
struct TvdbEpisode {
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    /// Air date (ISO 8601).
    #[serde(default)]
    aired: Option<String>,
    #[serde(default)]
    runtime: Option<i32>,
    #[serde(default)]
    image: Option<String>,
    #[serde(rename = "imageType", default)]
    image_type: Option<i64>,
    #[serde(rename = "isMovie", default)]
    is_movie: Option<i64>,
    #[serde(rename = "seasonNumber", default)]
    season_number: Option<i64>,
    /// Position within the season.
    #[serde(default)]
    number: Option<i64>,
    #[serde(rename = "absoluteNumber", default)]
    absolute_number: Option<i64>,
    #[serde(rename = "finaleType", default)]
    finale_type: Option<String>,
}

/// A remote / cross-provider id from `remoteIds` (sourceName + id).
#[derive(Debug, Deserialize)]
struct TvdbRemoteId {
    #[serde(rename = "sourceName", default)]
    source_name: Option<String>,
    id: String,
}

/// A company (network / studio / production company).
#[derive(Debug, Deserialize)]
struct TvdbCompany {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    slug: Option<String>,
}

/// A status record: `{ id, name }`.
#[derive(Debug, Deserialize)]
struct TvdbStatus {
    #[serde(default)]
    name: Option<String>,
}

/// A trailer record.
#[derive(Debug, Deserialize)]
struct TvdbTrailer {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    runtime: Option<i64>,
}

/// An artwork record from `GET /series/{id}/artworks` / `movies/{id}/artworks`.
///
/// The artwork type comes either embedded on the record (`type: { id, name }`
/// — some v4 response shapes) or as a bare `imageType` id resolved through
/// `GET /artwork/types`.
/// Source: <https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml>
#[derive(Debug, Deserialize)]
struct TvdbArtwork {
    #[serde(default)]
    image: Option<String>,
    #[serde(rename = "imageType", default)]
    image_type_id: Option<i64>,
    #[serde(rename = "type", default)]
    art_type: Option<TvdbArtworkType>,
    #[serde(default)]
    score: Option<f64>,
    #[serde(default)]
    width: Option<i64>,
    #[serde(default)]
    height: Option<i64>,
    #[serde(default)]
    language: Option<String>,
}

/// An artwork type — either embedded on an artwork record or from
/// `GET /artwork/types` (`ArtworkType: { id, name, slug }`).
#[derive(Debug, Deserialize)]
struct TvdbArtworkType {
    #[serde(default)]
    #[allow(dead_code)] // documents the API shape; resolution uses `name`
    id: Option<i64>,
    #[serde(default)]
    name: Option<String>,
}

/// An entry from `GET /artwork/types` — the id → name map for `imageType`.
#[derive(Debug, Deserialize)]
struct TvdbArtworkTypeEntry {
    id: i64,
    name: String,
}

// ---------------------------------------------------------------------------
// TvdbProvider
// ---------------------------------------------------------------------------

/// A metadata provider that queries the TVDb v4 API.
///
/// # Authentication
///
/// The provider uses **lazy login**: no network request is made at
/// construction time. Instead, the first call to [`search`](MetadataProvider::search)
/// or [`fetch_details`](MetadataProvider::fetch_details) performs a `POST /login`
/// to exchange the API key for a bearer token. If a 401 is received on any
/// subsequent request, the provider automatically re-logins and retries the
/// request once — transparent to the caller.
///
/// # Example
///
/// ```rust,ignore
/// use mariner_providers::TvdbProvider;
/// use mariner_providers::MetadataProvider;
///
/// let provider = TvdbProvider::new("your-api-key".to_string())?;
/// let results = provider.search("Inception", &LibraryType::Movie).await?;
/// ```
pub struct TvdbProvider {
    /// The shared HTTP client used for all requests.
    client: HttpClient,
    /// TVDb API key — kept for re-login if the token expires.
    api_key: String,
    /// The current bearer token, wrapped in a `Mutex` for interior mutability
    /// so that automatic token refresh works through `&self` methods.
    token: Mutex<Option<String>>,
    /// Per-process person-id → remote-ids cache. The IMDb bridge lives on a
    /// dedicated `GET /people/{id}/extended` call per distinct cast member, and
    /// a franchise's shared cast would otherwise be re-fetched for every
    /// enriched item. Successes only — a failed fetch is retried next time
    /// (lenient).
    person_ids_cache: std::sync::Mutex<std::collections::HashMap<i64, Vec<ProviderRemoteId>>>,
    /// Per-process artwork-type-id → name map (from `GET /artwork/types`),
    /// cached so the type map is fetched once per process, not once per item.
    /// Successes only — a failed fetch is retried next time (lenient); records
    /// whose type is embedded on the artwork (`type.name`) never need it.
    artwork_types_cache: std::sync::Mutex<Option<std::collections::HashMap<i64, String>>>,
    /// Override API base URL — used in tests with a mock server.
    #[cfg(test)]
    base_url: Option<String>,
}

/// Configuration for [`TvdbProvider::with_client_token`].
///
/// Bundle the three required parameters into a single struct so the
/// constructor stays at two parameters.
pub struct ClientTokenConfig {
    /// TVDb API key — kept for re-login if the token expires.
    pub api_key: String,
    /// HTTP client (typically pointed at a mock server).
    pub client: HttpClient,
    /// Pre-set bearer token (e.g. for tests that shouldn't hit the real
    /// login endpoint).
    pub token: String,
}

/// Configuration for [`TvdbProvider::with_mock_base`].
///
/// Bundle the four required parameters into a single struct so the
/// constructor stays at two parameters.
#[cfg(test)]
pub struct TvdbMockBaseConfig {
    /// TVDb API key — kept for re-login if the token expires.
    pub api_key: String,
    /// HTTP client (typically pointed at a mock server).
    pub client: HttpClient,
    /// Pre-set bearer token.
    pub token: String,
    /// Override API base URL (e.g. `mock_server.uri + "/v4"`).
    pub base_url: String,
}

impl TvdbProvider {
    /// Create a new `TvdbProvider` with the given TVDb API key.
    ///
    /// No network request is made at construction time — the first API call
    /// will perform the login lazily.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ProviderFailure`] if the HTTP client cannot
    /// be initialised (e.g. TLS backend failure).
    pub fn new(api_key: String) -> Result<Self, ProviderError> {
        let client = build_http_client()?;
        Ok(Self {
            client,
            api_key,
            token: Mutex::new(None),
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            artwork_types_cache: std::sync::Mutex::new(None),
            #[cfg(test)]
            base_url: None,
        })
    }

    /// Create a `TvdbProvider` with a custom HTTP client and a pre-set token
    /// (e.g. for tests that shouldn't hit the real login endpoint).
    pub fn with_client_token(config: ClientTokenConfig) -> Self {
        Self {
            client: config.client,
            api_key: config.api_key,
            token: Mutex::new(Some(config.token)),
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            artwork_types_cache: std::sync::Mutex::new(None),
            #[cfg(test)]
            base_url: None,
        }
    }

    /// Create a `TvdbProvider` pointed at a mock server URL — test only.
    #[cfg(test)]
    pub fn with_mock_base(config: TvdbMockBaseConfig) -> Self {
        Self {
            client: config.client,
            api_key: config.api_key,
            token: Mutex::new(Some(config.token)),
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            artwork_types_cache: std::sync::Mutex::new(None),
            base_url: Some(config.base_url),
        }
    }

    // -- internal helpers ---------------------------------------------------

    /// Return the API base URL, honouring any test override.
    fn api_base(&self) -> &str {
        #[cfg(test)]
        if let Some(ref url) = self.base_url {
            return url;
        }
        TVDB_API_BASE
    }

    /// Build a full API URL for the given path (e.g. `"search"`).
    fn api_url(&self, path: &str) -> String {
        format!("{}/{}", self.api_base(), path)
    }

    /// Return the current bearer token, if one has been obtained.
    fn current_token(&self) -> String {
        self.token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_default()
    }

    /// Pick the first non-empty content rating name.
    ///
    /// TVDb ratings are per-country records; the country-code format is not
    /// verified, so no region preference is applied — the provider's value is
    /// stored verbatim.
    fn pick_content_rating(ratings: &[TvdbContentRating]) -> Option<String> {
        ratings
            .iter()
            .find_map(|r| r.name.clone())
            .filter(|s| !s.trim().is_empty())
    }

    /// Ensure a token has been obtained (lazy login on first use).
    async fn ensure_token(&self) -> Result<(), ProviderError> {
        let need_login = self
            .token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none();
        if need_login {
            self.refresh_token().await?;
        }
        Ok(())
    }

    /// Login (or re-login) and update the stored token.
    ///
    /// Sends `POST /login` with `{"apikey": "<api_key>"}` and stores the
    /// returned bearer token.
    async fn refresh_token(&self) -> Result<(), ProviderError> {
        let url = self.api_url("login");

        let response = self
            .client
            .post(&url)
            .json(&serde_json::json!({ "apikey": self.api_key }))
            .send()
            .await
            .map_err(|e| {
                ProviderError::ProviderFailure(format!("TVDb login request failed: {e}"))
            })?;

        let status = response.status();

        if status == StatusCode::UNAUTHORIZED {
            return Err(ProviderError::InvalidCredentials(
                "TVDb login failed: invalid API key".to_string(),
            ));
        }

        if !status.is_success() {
            return Err(ProviderError::ProviderFailure(format!(
                "TVDb login returned HTTP {status}"
            )));
        }

        let body: TvdbLoginResponse = response.json().await.map_err(|e| {
            ProviderError::ProviderFailure(format!("failed to parse TVDb login response: {e}"))
        })?;

        *self.token.lock().unwrap_or_else(|e| e.into_inner()) = Some(body.data.token);

        Ok(())
    }

    /// Startup credential probe — performs the lazy login and surfaces a bad
    /// API key immediately (Issue 1: the key was previously never validated
    /// at boot, so a dead TVDb key silently starved TV enrichment). The
    /// caller (service builder) disables the provider on `InvalidCredentials`;
    /// transient failures keep it (the login retries lazily on first use).
    pub async fn validate_credentials(&self) -> Result<(), ProviderError> {
        self.ensure_token().await
    }

    /// Send a GET request, handling auth and auto-refresh on 401.
    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ProviderError> {
        let response = self.send_get(path, query).await?;
        let status = response.status();

        // On 401, refresh the token and retry exactly once.
        if status == StatusCode::UNAUTHORIZED {
            self.refresh_token().await?;
            return self.send_get_retry(path, query).await;
        }

        Self::check_response(response, status, path).await
    }

    /// Harvest the cross-provider `remote_ids` (e.g. the IMDb id) for each
    /// distinct person id seen in a details fetch.
    ///
    /// The series/movie `characters[]` only carries TVDb's own `peopleId`; the
    /// IMDb bridge lives on `GET /people/{id}/extended`. The distinct ids are
    /// fetched **concurrently** with a small bounded fan-out — a 30–60-person
    /// cast makes the IMDb harvest the dominant per-item cost, and a serial
    /// loop cost every show/movie N sequential round trips. The bound stays
    /// polite to the API; failures are lenient. Results are cached per person
    /// so a franchise's shared cast is fetched once per process, not once per
    /// enriched item; on any error the person simply yields no `remote_ids`
    /// rather than failing the whole fetch.
    async fn people_remote_ids(
        &self,
        people_ids: impl IntoIterator<Item = i64>,
    ) -> std::collections::HashMap<i64, Vec<ProviderRemoteId>> {
        /// Cap on concurrent `people/{id}/extended` fetches per harvest call.
        const FANOUT: usize = 8;

        let mut ids_by_person: std::collections::HashMap<i64, Vec<ProviderRemoteId>> =
            std::collections::HashMap::new();
        let mut uncached: Vec<i64> = Vec::new();
        for id in people_ids {
            // Cache hit: reuse the harvested ids and skip the HTTP call.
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

        let fetched: Vec<(i64, Result<TvdbPeopleExtendedDetail, ProviderError>)> =
            stream::iter(uncached.iter().copied())
                .map(|id| async move {
                    let detail = self
                        .get_json::<TvdbPeopleExtendedDetail>(&format!("people/{id}/extended"), &[])
                        .await;
                    (id, detail)
                })
                .buffer_unordered(FANOUT)
                .collect()
                .await;

        for (id, detail) in fetched {
            let ids: Vec<ProviderRemoteId> = detail
                .map(|d| {
                    d.remote_ids
                        .into_iter()
                        .filter_map(|r| {
                            r.source_name.map(|source_name| ProviderRemoteId {
                                source: source_name,
                                id: r.id,
                            })
                        })
                        .collect()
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

    /// Resolve the artwork-type id → name map from `GET /artwork/types`,
    /// cached per process so the map is fetched once, not once per item.
    ///
    /// A failure yields an empty map (lenient): records whose type is embedded
    /// on the artwork (`type.name`) still resolve, and the detail poster always
    /// survives. Type ids are NEVER hardcoded (decision A4 — the v4 swagger
    /// does not treat artwork type ids as stable).
    async fn artwork_types(&self) -> std::collections::HashMap<i64, String> {
        {
            let cache = self
                .artwork_types_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(map) = cache.as_ref() {
                return map.clone();
            }
        }
        let map = match self
            .get_json::<Vec<TvdbArtworkTypeEntry>>("artwork/types", &[])
            .await
        {
            Ok(entries) => entries.into_iter().map(|e| (e.id, e.name)).collect(),
            Err(_) => std::collections::HashMap::new(),
        };
        *self
            .artwork_types_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(map.clone());
        map
    }

    /// Harvest poster + backdrop artwork for a movie/series from its artworks
    /// endpoint (`movies/{id}/artworks` / `series/{id}/artworks`).
    ///
    /// One lenient call per item — a failure yields no image variants rather
    /// than failing the whole fetch (the detail's `image` poster always
    /// survives). The kinds Mariner displays are kept — poster, backdrop, and
    /// still (episode frames/thumbnails; items fall back to them when no
    /// poster row exists); the artwork's type is resolved from the embedded
    /// `type.name` or the cached `/artwork/types` map.
    async fn fetch_artworks(&self, owner_path: &str) -> Vec<ProviderImage> {
        let types = self.artwork_types().await;
        let Ok(artworks) = self
            .get_json::<Vec<TvdbArtwork>>(&format!("{owner_path}/artworks"), &[])
            .await
        else {
            return Vec::new();
        };
        artworks
            .into_iter()
            .filter_map(|art| {
                let url = Self::absolutize_image_url(art.image.filter(|u| !u.is_empty()))?;
                let kind = art
                    .art_type
                    .as_ref()
                    .and_then(|t| t.name.as_deref())
                    .or_else(|| {
                        art.image_type_id
                            .and_then(|id| types.get(&id).map(String::as_str))
                    })
                    .and_then(Self::normalize_artwork_kind)?;
                Some(ProviderImage {
                    url,
                    image_type: Some(kind.to_owned()),
                    width: art.width,
                    height: art.height,
                    language: art.language,
                    score: art.score,
                })
            })
            .collect()
    }

    /// Map a TVDb artwork type name ("Poster", "Background", "Fanart", …)
    /// onto Mariner's kind vocabulary. Unknown kinds are skipped — the caller
    /// drops them.
    fn normalize_artwork_kind(name: &str) -> Option<&'static str> {
        match name.trim().to_ascii_lowercase().as_str() {
            "poster" => Some("poster"),
            "background" | "fanart" => Some("backdrop"),
            "still" | "thumbnail" => Some("still"),
            _ => None,
        }
    }

    /// The v4 API returns artwork `image` values as paths RELATIVE to the
    /// artwork CDN (e.g. `/banners/episodes/72227/78314.jpg`). Mariner stores
    /// and fetches absolute URLs — a relative URL fails reqwest with "builder
    /// error" in the image service and 500s every episode poster (Issue 7).
    /// Prefix the CDN when the value is a path; absolute URLs pass through.
    /// Empty/whitespace values (character records carry `"image": ""` for
    /// people without photos) become no-image rather than seeding a `""`
    /// that 502s the image service's origin fetch (Issue 11).
    fn absolutize_image_url(url: Option<String>) -> Option<String> {
        url.and_then(|u| {
            if u.trim().is_empty() {
                None
            } else if u.starts_with('/') {
                Some(format!("{TVDB_ARTWORK_BASE}{u}"))
            } else {
                Some(u)
            }
        })
    }

    /// Search with TVDb's search-payload image/overview fields; shared by the
    /// plain search and the request explorer's richer search.
    async fn search_hits(
        &self,
        query: &str,
        media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchHit>, ProviderError> {
        // Lazy login on first use.
        self.ensure_token().await?;

        let (tvdb_type, provider_media_type, prefix) = match media_type {
            LibraryType::Movie => ("movie", ProviderMediaType::Movie, PROVIDER_ID_MOVIE_PREFIX),
            LibraryType::Tv => ("series", ProviderMediaType::Tv, PROVIDER_ID_TV_PREFIX),
            other => {
                return Err(ProviderError::ProviderFailure(format!(
                    "TVDb search does not support media type: {other:?}"
                )))
            }
        };

        let results: Vec<TvdbSearchResult> = self
            .get_json("search", &[("query", query), ("type", tvdb_type)])
            .await?;

        let hits: Vec<ProviderSearchHit> = results
            .into_iter()
            .map(|r| {
                let tvdb_id = r.tvdb_id.or(r.id).unwrap_or_default();
                let title = r.name.unwrap_or_default();
                let year = r.year.as_ref().and_then(|y| y.parse::<i64>().ok());
                ProviderSearchHit {
                    result: ProviderSearchResult {
                        provider_id: format!("{prefix}{tvdb_id}"),
                        title,
                        year,
                        media_type: provider_media_type.clone(),
                    },
                    overview: r.overview.filter(|value| !value.trim().is_empty()),
                    poster_url: Self::absolutize_image_url(r.image_url),
                    alternate_titles: Vec::new(),
                }
            })
            .collect();

        if hits.is_empty() {
            return Err(ProviderError::NotFound(query.to_string()));
        }

        Ok(hits)
    }

    /// One-call display summary for request submission. No cast, people
    /// remote-id fan-out, artworks, seasons, or episodes.
    async fn fetch_summary_internal(
        &self,
        provider_id: &str,
    ) -> Result<ProviderMetadata, ProviderError> {
        self.ensure_token().await?;
        let (tvdb_id, media_type) =
            if let Some(id_str) = provider_id.strip_prefix(PROVIDER_ID_MOVIE_PREFIX) {
                (id_str, ProviderMediaType::Movie)
            } else if let Some(id_str) = provider_id.strip_prefix(PROVIDER_ID_TV_PREFIX) {
                (id_str, ProviderMediaType::Tv)
            } else {
                return Err(ProviderError::NotFound(provider_id.to_string()));
            };

        match media_type {
            ProviderMediaType::Movie => {
                let detail: TvdbMovieExtendedDetail = self
                    .get_json(&format!("movies/{tvdb_id}/extended"), &[])
                    .await
                    .map_err(|e| match e {
                        ProviderError::NotFound(_) => {
                            ProviderError::NotFound(provider_id.to_string())
                        }
                        other => other,
                    })?;
                Ok(ProviderMetadata {
                    provider_id: provider_id.to_string(),
                    title: detail.name.unwrap_or_default(),
                    year: detail.year.as_ref().and_then(|y| y.parse::<i64>().ok()),
                    media_type: ProviderMediaType::Movie,
                    runtime: detail.runtime.map(|r| r as i64),
                    overview: detail.overview,
                    poster_url: Self::absolutize_image_url(detail.image),
                    provider: "tvdb".to_string(),
                    content_rating: Self::pick_content_rating(&detail.content_ratings),
                    ..Default::default()
                })
            }
            ProviderMediaType::Tv => {
                let detail: TvdbSeriesExtendedDetail = self
                    .get_json(&format!("series/{tvdb_id}/extended"), &[])
                    .await
                    .map_err(|e| match e {
                        ProviderError::NotFound(_) => {
                            ProviderError::NotFound(provider_id.to_string())
                        }
                        other => other,
                    })?;
                Ok(ProviderMetadata {
                    provider_id: provider_id.to_string(),
                    title: detail.name.unwrap_or_default(),
                    year: detail.year.as_ref().and_then(|y| y.parse::<i64>().ok()),
                    media_type: ProviderMediaType::Tv,
                    runtime: detail.average_runtime.map(|r| r as i64),
                    overview: detail.overview,
                    poster_url: Self::absolutize_image_url(detail.image),
                    provider: "tvdb".to_string(),
                    release_date: detail.first_aired,
                    content_rating: Self::pick_content_rating(&detail.content_ratings),
                    ..Default::default()
                })
            }
            ProviderMediaType::Music | ProviderMediaType::Other(_) => {
                Err(ProviderError::NotFound(provider_id.to_string()))
            }
        }
    }

    /// Send a GET request without token refresh (used for the retry).
    async fn send_get_retry<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ProviderError> {
        let response = self.send_get(path, query).await?;
        let status = response.status();
        Self::check_response(response, status, path).await
    }

    /// Build and send the GET request with the current auth header.
    async fn send_get(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<reqwest::Response, ProviderError> {
        let url = self.api_url(path);

        self.client
            .get(&url)
            .header("Authorization", self.auth_header())
            .query(query)
            .send()
            .await
            .map_err(|e| ProviderError::ProviderFailure(format!("HTTP request failed: {e}")))
    }

    /// Build the `Authorization` header value.
    fn auth_header(&self) -> String {
        format!("Bearer {}", self.current_token())
    }

    /// Check the response status and deserialize through the TVDb envelope.
    async fn check_response<T: for<'de> Deserialize<'de>>(
        response: reqwest::Response,
        status: StatusCode,
        path: &str,
    ) -> Result<T, ProviderError> {
        if status == StatusCode::NOT_FOUND {
            return Err(ProviderError::NotFound(format!(
                "TVDb returned 404 for {path}"
            )));
        }

        if status == StatusCode::TOO_MANY_REQUESTS {
            return Err(ProviderError::RateLimited(
                "TVDb rate limit exceeded".to_string(),
            ));
        }

        if !status.is_success() {
            return Err(ProviderError::ProviderFailure(format!(
                "TVDb returned HTTP {status}"
            )));
        }

        // TVDb v4 wraps data in a `{"data":..., "status": "..."}` envelope.
        let envelope: TvdbApiResponse<T> = response.json().await.map_err(|e| {
            ProviderError::ProviderFailure(format!("failed to parse TVDb response: {e}"))
        })?;

        envelope.data.ok_or_else(|| {
            ProviderError::ProviderFailure(
                "TVDb response missing data field (status unknown)".to_string(),
            )
        })
    }
}

// ---------------------------------------------------------------------------
// Trait implementation
// ---------------------------------------------------------------------------

#[async_trait]
impl MatchProvider for TvdbProvider {
    fn name(&self) -> &'static str {
        "tvdb"
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        None // No published numeric rate limit per TVDb docs
    }

    async fn search(
        &self,
        query: &str,
        media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        Ok(self
            .search_hits(query, media_type)
            .await?
            .into_iter()
            .map(|hit| hit.result)
            .collect())
    }

    async fn search_with_details(
        &self,
        query: &str,
        media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchHit>, ProviderError> {
        self.search_hits(query, media_type).await
    }

    async fn fetch_summary(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        self.fetch_summary_internal(provider_id).await
    }

    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        // Lazy login on first use.
        self.ensure_token().await?;

        // Parse the provider_id to determine the type and numeric TVDb ID.
        let (tvdb_id, media_type) =
            if let Some(id_str) = provider_id.strip_prefix(PROVIDER_ID_MOVIE_PREFIX) {
                (id_str, ProviderMediaType::Movie)
            } else if let Some(id_str) = provider_id.strip_prefix(PROVIDER_ID_TV_PREFIX) {
                (id_str, ProviderMediaType::Tv)
            } else {
                return Err(ProviderError::NotFound(provider_id.to_string()));
            };

        match media_type {
            ProviderMediaType::Movie => {
                let detail: TvdbMovieExtendedDetail = self
                    .get_json(&format!("movies/{tvdb_id}/extended"), &[])
                    .await
                    .map_err(|e| match e {
                        ProviderError::NotFound(_) => {
                            ProviderError::NotFound(provider_id.to_string())
                        }
                        other => other,
                    })?;

                let year = detail.year.as_ref().and_then(|y| y.parse::<i64>().ok());

                let genres: Vec<ProviderGenre> = detail
                    .genres
                    .into_iter()
                    .map(|g| ProviderGenre {
                        provider_id: Some(g.id.to_string()),
                        name: g.name,
                        remote_ids: vec![],
                    })
                    .collect();

                // Collect every distinct TVDb people id so the lenient,
                // per-person `remoteIds` harvest is fetched exactly once each.
                let people_ids: std::collections::HashSet<i64> = detail
                    .characters
                    .iter()
                    .filter_map(|c| c.people_id)
                    .collect();
                let people_remote_ids = self.people_remote_ids(people_ids).await;

                let cast: Vec<ProviderCastMember> = detail
                    .characters
                    .into_iter()
                    .map(|c| {
                        let person_ids = c
                            .people_id
                            .and_then(|id| people_remote_ids.get(&id).cloned())
                            .unwrap_or_default();
                        ProviderCastMember {
                            provider_id: c.people_id.map(|id| id.to_string()),
                            name: c.person_name.unwrap_or_default(),
                            character: c.name,
                            order: c.sort,
                            image_url: Self::absolutize_image_url(c.image),
                            remote_ids: person_ids,
                        }
                    })
                    .collect();

                // Landscape artwork lives on the dedicated artworks endpoint —
                // one lenient call; the detail `image` poster always survives even if it
                // fails).
                let images = self.fetch_artworks(&format!("movies/{tvdb_id}")).await;

                Ok(ProviderMetadata {
                    provider_id: provider_id.to_string(),
                    title: detail.name.unwrap_or_default(),
                    year,
                    media_type: ProviderMediaType::Movie,
                    runtime: detail.runtime.map(|r| r as i64),
                    overview: detail.overview,
                    poster_url: Self::absolutize_image_url(detail.image),
                    provider: "tvdb".to_string(),
                    release_date: None,
                    // TVDb's `score` is a raw search/relevance signal (0-100k),
                    // NOT a /10 rating — never surface it as `vote_average`
                    // (Issue 13).
                    vote_average: None,
                    vote_count: None,
                    content_rating: Self::pick_content_rating(&detail.content_ratings),
                    genres,
                    cast,
                    crew: vec![],
                    seasons: vec![],
                    artist_credits: vec![],
                    images,
                    ..Default::default()
                })
            }
            ProviderMediaType::Tv => {
                // Request the extended record WITH episodes: `meta=episodes` is
                // what makes TVDb embed `episodes[]` (verified in the Phase-0
                // spike). Without it, episodes would be silently dropped.
                let detail: TvdbSeriesExtendedDetail = self
                    .get_json(
                        &format!("series/{tvdb_id}/extended"),
                        &[("meta", "episodes")],
                    )
                    .await
                    .map_err(|e| match e {
                        ProviderError::NotFound(_) => {
                            ProviderError::NotFound(provider_id.to_string())
                        }
                        other => other,
                    })?;

                let year = detail.year.as_ref().and_then(|y| y.parse::<i64>().ok());

                let genres: Vec<ProviderGenre> = detail
                    .genres
                    .into_iter()
                    .map(|g| ProviderGenre {
                        provider_id: Some(g.id.to_string()),
                        name: g.name,
                        remote_ids: vec![],
                    })
                    .collect();

                // Collect every distinct TVDb people id so the lenient,
                // per-person `remoteIds` harvest is fetched exactly once each.
                let people_ids: std::collections::HashSet<i64> = detail
                    .characters
                    .iter()
                    .filter_map(|c| c.people_id)
                    .collect();
                let people_remote_ids = self.people_remote_ids(people_ids).await;

                let cast: Vec<ProviderCastMember> = detail
                    .characters
                    .into_iter()
                    .map(|c| {
                        let person_ids = c
                            .people_id
                            .and_then(|id| people_remote_ids.get(&id).cloned())
                            .unwrap_or_default();
                        ProviderCastMember {
                            provider_id: c.people_id.map(|id| id.to_string()),
                            name: c.person_name.unwrap_or_default(),
                            character: c.name,
                            order: c.sort,
                            image_url: Self::absolutize_image_url(c.image),
                            remote_ids: person_ids,
                        }
                    })
                    .collect();

                // Group the embedded episodes (keyed by season id) so each
                // season carries its episodes. Specials (season 0) episodes are
                // grouped under key 0 and backfilled when the series' season
                // list includes a "Specials" season — a deliberate asymmetry
                // with the TMDb mapper, which skips the extra `season/0` call
                // entirely: TVDb ships specials inside the one `meta=episodes`
                // payload, so keeping them costs nothing and lets S00 files
                // match their metadata.
                let mut episodes_by_show: std::collections::HashMap<i64, Vec<ProviderEpisode>> =
                    std::collections::HashMap::new();
                for ep in detail.episodes {
                    let sn = ep.season_number.unwrap_or_default();
                    episodes_by_show
                        .entry(sn)
                        .or_default()
                        .push(ProviderEpisode {
                            season_number: sn,
                            episode_number: ep.number.unwrap_or_default(),
                            name: ep.name,
                            overview: ep.overview,
                            air_date: ep.aired,
                            still_url: Self::absolutize_image_url(ep.image),
                            runtime: ep.runtime.map(|r| r as i64),
                            vote_average: None,
                            vote_count: None,
                            provider_id: Some(ep.id.to_string()),
                            remote_ids: vec![],
                            absolute_number: ep.absolute_number,
                            year: None,
                            finale_type: ep.finale_type,
                            episode_type: None,
                            is_movie: ep.is_movie.map(|v| v != 0),
                            production_code: None,
                            image_type: ep.image_type,
                        });
                }

                let seasons: Vec<ProviderSeason> = {
                    let mut seasons: Vec<ProviderSeason> = Vec::new();
                    for s in detail.seasons {
                        let mut provider_season = ProviderSeason {
                            season_number: s.number,
                            episode_count: Some(
                                episodes_by_show
                                    .get(&s.number)
                                    .map(|v| v.len() as i64)
                                    .unwrap_or(0),
                            ),
                            provider_id: Some(s.id.to_string()),
                            name: s.name,
                            poster_url: Self::absolutize_image_url(s.image),
                            overview: None,
                            episodes: episodes_by_show.remove(&s.number).unwrap_or_default(),
                            ..Default::default()
                        };
                        // Season trailers live on the per-season extended record
                        // (`SeasonBaseRecord` in the series response carries none)
                        // — one `seasons/{id}/extended` call per season, serial
                        // and lenient (a bad season must not fail the whole show).
                        if let Ok(season_detail) = self
                            .get_json::<TvdbSeasonExtendedDetail>(
                                &format!("seasons/{}/extended", s.id),
                                &[],
                            )
                            .await
                        {
                            provider_season.trailers = season_detail
                                .trailers
                                .into_iter()
                                .map(|t| ProviderTrailer {
                                    name: t.name,
                                    url: t.url,
                                    language: t.language,
                                    runtime: t.runtime,
                                    kind: Some("Trailer".to_owned()),
                                    is_official: None,
                                    provider_id: t.id.map(|id| id.to_string()),
                                    site: None,
                                    published_at: None,
                                })
                                .collect();
                        }
                        seasons.push(provider_season);
                    }
                    seasons
                };

                let remote_ids: Vec<ProviderRemoteId> = detail
                    .remote_ids
                    .into_iter()
                    .filter_map(|r| {
                        r.source_name.map(|source_name| ProviderRemoteId {
                            source: source_name,
                            id: r.id,
                        })
                    })
                    .collect();

                let companies: Vec<ProviderCompany> = detail
                    .companies
                    .into_iter()
                    .filter_map(|c| {
                        c.name.map(|name| ProviderCompany {
                            name,
                            provider_id: c.id.map(|id| id.to_string()),
                            slug: c.slug,
                        })
                    })
                    .collect();

                let content_ratings: Vec<ProviderContentRating> = detail
                    .content_ratings
                    .iter()
                    .filter_map(|c| {
                        c.name.as_ref().map(|rating| ProviderContentRating {
                            rating: rating.clone(),
                            country: c.country.clone(),
                        })
                    })
                    .collect();

                let trailers: Vec<ProviderTrailer> = detail
                    .trailers
                    .into_iter()
                    .map(|t| ProviderTrailer {
                        name: t.name,
                        url: t.url,
                        language: t.language,
                        runtime: t.runtime,
                        kind: Some("Trailer".to_owned()),
                        is_official: None,
                        provider_id: t.id.map(|id| id.to_string()),
                        site: None,
                        published_at: None,
                    })
                    .collect();

                // Landscape artwork lives on the dedicated artworks endpoint —
                // one lenient call; the detail `image` poster always survives even if it
                // fails).
                let images = self.fetch_artworks(&format!("series/{tvdb_id}")).await;

                Ok(ProviderMetadata {
                    provider_id: provider_id.to_string(),
                    title: detail.name.unwrap_or_default(),
                    year,
                    media_type: ProviderMediaType::Tv,
                    runtime: detail.average_runtime.map(|r| r as i64),
                    overview: detail.overview,
                    poster_url: Self::absolutize_image_url(detail.image),
                    provider: "tvdb".to_string(),
                    release_date: detail.first_aired.as_deref().map(str::to_owned),
                    // TVDb's `score` is a raw search/relevance signal (0-100k),
                    // NOT a /10 rating — never surface it as `vote_average`
                    // (Issue 13); `score` below stays as the popularity signal.
                    vote_average: None,
                    vote_count: None,
                    content_rating: Self::pick_content_rating(&detail.content_ratings),
                    genres,
                    cast,
                    crew: vec![],
                    seasons,
                    artist_credits: vec![],
                    remote_ids,
                    companies,
                    content_ratings,
                    networks: detail
                        .original_network
                        .and_then(|n| {
                            n.name.map(|name| ProviderCompany {
                                name,
                                provider_id: n.id.map(|id| id.to_string()),
                                slug: n.slug,
                            })
                        })
                        .into_iter()
                        .collect(),
                    status: detail.status.and_then(|s| s.name),
                    original_language: detail.original_language,
                    original_country: detail.original_country,
                    first_aired: detail.first_aired.as_deref().map(str::to_owned),
                    last_aired: detail.last_aired,
                    next_aired: detail.next_aired,
                    average_runtime: detail.average_runtime.map(|r| r as i64),
                    slug: detail.slug,
                    score: detail.score,
                    trailers,
                    images,
                    ..Default::default()
                })
            }
            // Safety net — unreachable in practice (provider_id prefix parsing
            // only yields Movie or Tv), but kept as an explicit error rather
            // than a panic in case a future refactor introduces a new variant.
            _ => Err(ProviderError::ProviderFailure(
                "unsupported media type for TVDb details".into(),
            )),
        }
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_json, header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    // -- canned fixtures ----------------------------------------------------

    fn login_success_body() -> serde_json::Value {
        serde_json::json!({
            "data": {
                "token": "eyJhbGciOiJIUzI1NiJ9.test-token"
            },
            "status": "success"
        })
    }

    fn movie_search_body() -> serde_json::Value {
        serde_json::json!({
            "data": [
                {
                    "tvdb_id": "12345",
                    "name": "Inception",
                    "type": "movie",
                    "year": "2010",
                    "image_url": "https://artworks.thetvdb.com/poster.jpg",
                    "overview": "Cobb, a skilled thief who commits corporate espionage."
                }
            ],
            "status": "success"
        })
    }

    fn series_search_body() -> serde_json::Value {
        serde_json::json!({
            "data": [
                {
                    "tvdb_id": "67890",
                    "name": "Breaking Bad",
                    "type": "series",
                    "year": "2008",
                    "image_url": "https://artworks.thetvdb.com/poster.jpg",
                    "overview": "A high school chemistry teacher diagnosed with cancer."
                }
            ],
            "status": "success"
        })
    }

    fn empty_search_body() -> serde_json::Value {
        serde_json::json!({
            "data": [],
            "status": "success"
        })
    }

    fn movie_detail_body() -> serde_json::Value {
        serde_json::json!({
            "data": {
                "name": "Inception",
                "year": "2010",
                "runtime": 148,
                "image": "https://artworks.thetvdb.com/poster.jpg",
                "score": 8.4,
                "contentRatings": [
                    {"id": 245, "name": "PG-13", "country": "USA", "contentType": "movie"}
                ]
            },
            "status": "success"
        })
    }

    fn series_detail_body() -> serde_json::Value {
        serde_json::json!({
            "data": {
                "name": "Breaking Bad",
                "year": "2008",
                "firstAired": "2008-01-20",
                "averageRuntime": 47,
                "image": "https://artworks.thetvdb.com/series-poster.jpg",
                "score": 8.9,
                "slug": "breaking-bad",
                "contentRatings": [
                    {"id": 246, "name": "TV-MA", "country": "USA", "contentType": "series"}
                ],
                "remoteIds": [
                    {"id": "tt0903747", "type": 2, "sourceName": "IMDB"},
                    {"id": "1396", "type": 12, "sourceName": "TheMovieDB.com"}
                ],
                "seasons": [
                    {"id": 1, "number": 1, "name": "Season 1", "image": "https://artworks.thetvdb.com/s1.jpg"}
                ],
                "episodes": [
                    {"id": 101, "name": "Pilot", "overview": "A teacher turns to crime.",
                     "aired": "2008-01-20", "runtime": 58, "image": "https://artworks.thetvdb.com/e101.jpg",
                     "imageType": 11, "seasonNumber": 1, "number": 1, "absoluteNumber": 1,
                     "finaleType": null}
                ]
            },
            "status": "success"
        })
    }

    fn artwork_types_body() -> serde_json::Value {
        serde_json::json!({
            "data": [
                {"id": 1, "name": "poster"},
                {"id": 2, "name": "background"}
            ],
            "status": "success"
        })
    }

    /// Artworks for a movie/series: poster (type 1), backdrop (type 2) and a
    /// banner with an unknown type id (3) that must be dropped by the mapper.
    fn artworks_body() -> serde_json::Value {
        serde_json::json!({
            "data": [
                {"id": 1, "image": "https://artworks.thetvdb.com/poster.jpg",
                 "imageType": 1, "score": 7.0, "width": 500, "height": 750,
                 "language": "eng"},
                {"id": 2, "image": "https://artworks.thetvdb.com/backdrop.jpg",
                 "imageType": 2, "score": 9.5, "width": 1920, "height": 1080,
                 "language": "eng"},
                {"id": 3, "image": "https://artworks.thetvdb.com/banner.jpg",
                 "imageType": 3, "score": 5.0}
            ],
            "status": "success"
        })
    }

    /// Issue 7: the v4 API returns artwork paths RELATIVE to the CDN
    /// (`/banners/...`) — they must be absolutized before storage or the
    /// image service's fetch fails with a reqwest "builder error" (500s on
    /// every TVDb-enriched episode poster).
    #[test]
    fn absolutize_image_url_prefixes_relative_cdn_paths() {
        assert_eq!(
            TvdbProvider::absolutize_image_url(Some("/banners/episodes/72227/78314.jpg".into())),
            Some("https://artworks.thetvdb.com/banners/episodes/72227/78314.jpg".into())
        );
        // Absolute URLs (the existing fixtures' shape) pass through unchanged.
        assert_eq!(
            TvdbProvider::absolutize_image_url(Some(
                "https://artworks.thetvdb.com/poster.jpg".into()
            )),
            Some("https://artworks.thetvdb.com/poster.jpg".into())
        );
        assert_eq!(TvdbProvider::absolutize_image_url(None), None);
    }

    /// Issue 11: character records carry `"image": ""` for people without
    /// photos — empty/whitespace URLs must become no-image instead of seeding
    /// a `""` that 502s the image service's origin fetch. Relative CDN paths
    /// are still prefixed and absolute URLs still pass through.
    #[test]
    fn absolutize_image_url_treats_empty_as_none() {
        assert_eq!(TvdbProvider::absolutize_image_url(Some("".into())), None);
        assert_eq!(TvdbProvider::absolutize_image_url(Some("  ".into())), None);
        assert_eq!(
            TvdbProvider::absolutize_image_url(Some("/banners/episodes/72227/78314.jpg".into())),
            Some("https://artworks.thetvdb.com/banners/episodes/72227/78314.jpg".into())
        );
        assert_eq!(
            TvdbProvider::absolutize_image_url(Some(
                "https://artworks.thetvdb.com/poster.jpg".into()
            )),
            Some("https://artworks.thetvdb.com/poster.jpg".into())
        );
    }

    /// Set up a mock server and a `TvdbProvider` pointed at it.
    ///
    /// The mock server URI is used as-is so that `api_url("search")` produces
    /// a path of `/v4/search` (matching the expected API path after
    /// `/v4/...`). The provider is constructed with a pre-set token so the
    /// lazy-login step does not issue a real HTTP request.
    async fn mock_setup() -> (MockServer, TvdbProvider) {
        let server = MockServer::start().await;
        let client = crate::http_client::build_test_http_client();
        let base = format!("{}/v4", server.uri());
        let provider = TvdbProvider::with_mock_base(TvdbMockBaseConfig {
            api_key: "test-api-key".into(),
            client,
            token: "test-bearer-token".into(),
            base_url: base,
        });
        (server, provider)
    }

    /// Create a provider that's configured with both mock base and lazy
    /// login (no pre-set token) — used for login-related tests.
    async fn mock_setup_unauthenticated() -> (MockServer, TvdbProvider) {
        let server = MockServer::start().await;
        let client = crate::http_client::build_test_http_client();
        let base = format!("{}/v4", server.uri());
        // Use a provider with no token to trigger lazy login.
        let provider = TvdbProvider {
            client,
            api_key: "test-api-key".into(),
            token: Mutex::new(None),
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            artwork_types_cache: std::sync::Mutex::new(None),
            base_url: Some(base),
        };
        (server, provider)
    }

    // -- canonical provider id ---------------------------------------------

    #[tokio::test]
    async fn tvdb_canonical_provider_id_scopes_bare_ids_and_passes_through_scoped() {
        let (server, provider) = mock_setup_unauthenticated().await;
        println!("{server:?}"); // keep the server bound for the provider's lifetime
                                // Bare id is prefixed per library type.
        assert_eq!(
            provider.canonical_provider_id("12345", &LibraryType::Movie),
            "tvdb-movie-12345"
        );
        assert_eq!(
            provider.canonical_provider_id("67890", &LibraryType::Tv),
            "tvdb-tv-67890"
        );
        // Already-scoped ids pass through unchanged, regardless of library type.
        assert_eq!(
            provider.canonical_provider_id("tvdb-movie-12345", &LibraryType::Tv),
            "tvdb-movie-12345"
        );
        assert_eq!(
            provider.canonical_provider_id("tvdb-tv-67890", &LibraryType::Movie),
            "tvdb-tv-67890"
        );
        // Non-movie/tv library types fall back to identity.
        assert_eq!(
            provider.canonical_provider_id("12345", &LibraryType::Music),
            "12345"
        );
    }

    // -- login tests --------------------------------------------------------

    #[tokio::test]
    async fn tvdb_login_successful_token_exchange() {
        let (server, provider) = mock_setup_unauthenticated().await;

        // Mount the login endpoint mock.
        Mock::given(method("POST"))
            .and(path("/v4/login"))
            .and(body_json(serde_json::json!({"apikey": "test-api-key"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(login_success_body()))
            .mount(&server)
            .await;

        // Provide a search mock for the actual request after login.
        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Inception"))
            .and(header(
                "Authorization",
                "Bearer eyJhbGciOiJIUzI1NiJ9.test-token",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_search_body()))
            .mount(&server)
            .await;

        // This should trigger lazy login + search.
        let results = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect("search should succeed after login");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tvdb-movie-12345");
    }

    #[tokio::test]
    async fn tvdb_login_failure_returns_invalid_credentials() {
        let (server, provider) = mock_setup_unauthenticated().await;

        Mock::given(method("POST"))
            .and(path("/v4/login"))
            .and(body_json(serde_json::json!({"apikey": "test-api-key"})))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;

        let err = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect_err("should error on failed login");

        assert!(
            matches!(&err, ProviderError::InvalidCredentials(msg) if msg.contains("invalid API key")),
            "expected InvalidCredentials, got {err:?}"
        );
    }

    /// Issue 1: the startup credential probe must surface a bad key as
    /// `InvalidCredentials` (so the service builder can disable the provider
    /// and warn) rather than letting it fail lazily on the first enrichment.
    #[tokio::test]
    async fn tvdb_validate_credentials_rejects_bad_key() {
        let (server, provider) = mock_setup_unauthenticated().await;

        Mock::given(method("POST"))
            .and(path("/v4/login"))
            .and(body_json(serde_json::json!({"apikey": "test-api-key"})))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;

        let err = provider
            .validate_credentials()
            .await
            .expect_err("bad key must fail the probe");
        assert!(
            matches!(&err, ProviderError::InvalidCredentials(_)),
            "expected InvalidCredentials, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tvdb_validate_credentials_accepts_valid_key() {
        let (server, provider) = mock_setup_unauthenticated().await;

        Mock::given(method("POST"))
            .and(path("/v4/login"))
            .and(body_json(serde_json::json!({"apikey": "test-api-key"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(login_success_body()))
            .mount(&server)
            .await;

        provider
            .validate_credentials()
            .await
            .expect("valid key must pass the probe");
    }

    // -- search tests -------------------------------------------------------

    #[tokio::test]
    async fn tvdb_search_movie_returns_expected_results() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Inception"))
            .and(query_param("type", "movie"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect("search should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tvdb-movie-12345");
        assert_eq!(results[0].title, "Inception");
        assert_eq!(results[0].year, Some(2010));
        assert_eq!(results[0].media_type, ProviderMediaType::Movie);
    }

    #[tokio::test]
    async fn tvdb_search_with_details_returns_overview_and_poster() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Inception"))
            .and(query_param("type", "movie"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_search_body()))
            .mount(&server)
            .await;

        let hits = provider
            .search_with_details("Inception", &LibraryType::Movie)
            .await
            .expect("search should succeed");
        assert_eq!(hits.len(), 1);
        assert!(hits[0]
            .overview
            .as_deref()
            .is_some_and(|value| value.contains("Cobb")));
        assert_eq!(
            hits[0].poster_url.as_deref(),
            Some("https://artworks.thetvdb.com/poster.jpg")
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_summary_uses_the_single_extended_call() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/12345/extended"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_detail_body()))
            .mount(&server)
            .await;

        let summary = provider
            .fetch_summary("tvdb-movie-12345")
            .await
            .expect("summary should succeed");
        assert_eq!(summary.title, "Inception");
        assert_eq!(summary.year, Some(2010));
        assert_eq!(summary.runtime, Some(148));
        assert!(summary
            .poster_url
            .as_deref()
            .is_some_and(|v| v.contains("artworks.thetvdb.com")));
    }

    #[tokio::test]
    async fn tvdb_search_tv_returns_expected_results() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Breaking Bad"))
            .and(query_param("type", "series"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(series_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Breaking Bad", &LibraryType::Tv)
            .await
            .expect("search should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tvdb-tv-67890");
        assert_eq!(results[0].title, "Breaking Bad");
        assert_eq!(results[0].year, Some(2008));
        assert_eq!(results[0].media_type, ProviderMediaType::Tv);
    }

    #[tokio::test]
    async fn tvdb_search_empty_results_for_unknown_query() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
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
    async fn tvdb_search_returns_not_found_for_404() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "unknown"))
            .respond_with(ResponseTemplate::new(404))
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
    async fn tvdb_search_returns_invalid_credential_for_401() {
        let (server, provider) = mock_setup().await;

        // First request uses the initial token and gets 401.
        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;

        // The auto-refresh will POST to /login — return a new token.
        Mock::given(method("POST"))
            .and(path("/v4/login"))
            .respond_with(ResponseTemplate::new(200).set_body_json(login_success_body()))
            .mount(&server)
            .await;

        // The retry should succeed with the refreshed token.
        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Inception"))
            .and(header(
                "Authorization",
                "Bearer eyJhbGciOiJIUzI1NiJ9.test-token",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect("search should succeed after token refresh");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tvdb-movie-12345");
    }

    #[tokio::test]
    async fn tvdb_search_returns_rate_limited_for_429() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .respond_with(ResponseTemplate::new(429))
            .mount(&server)
            .await;

        let err = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect_err("should error on 429");

        assert!(
            matches!(&err, ProviderError::RateLimited(msg) if msg.contains("rate limit")),
            "expected RateLimited(rate limit), got {err:?}"
        );
    }

    #[tokio::test]
    async fn tvdb_search_malformed_response_does_not_panic() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .respond_with(ResponseTemplate::new(200).set_body_string("not valid json at all"))
            .mount(&server)
            .await;

        let err = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect_err("should error on malformed response");

        assert!(
            matches!(&err, ProviderError::ProviderFailure(msg) if msg.contains("failed to parse")),
            "expected ProviderFailure(parse error), got {err:?}"
        );
    }

    // -- fetch_details tests ------------------------------------------------

    #[tokio::test]
    async fn tvdb_fetch_details_movie_returns_full_metadata() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/12345/extended"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_detail_body()))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tvdb-movie-12345")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tvdb-movie-12345");
        assert_eq!(meta.title, "Inception");
        assert_eq!(meta.year, Some(2010));
        assert_eq!(meta.media_type, ProviderMediaType::Movie);
        assert_eq!(meta.runtime, Some(148));
        assert_eq!(meta.content_rating.as_deref(), Some("PG-13"));
        // Issue 13: TVDb's `score` is a relevance signal, not a /10 rating —
        // it must never populate `vote_average`.
        assert_eq!(meta.vote_average, None);
        assert_eq!(meta.provider, "tvdb");
        // Poster URL should be present.
        let poster = meta.poster_url.expect("poster_url should be present");
        assert!(poster.starts_with("https://artworks.thetvdb.com"));
    }

    /// Issue 7: `GET /movies/{id}/extended` returns `"contentRatings": null`
    /// (and `"genres": null`, `"characters": null`) for movies — an explicit
    /// JSON null must deserialize as an empty default instead of aborting the
    /// whole detail fetch (32 Arabic movie fallbacks failed on this).
    #[tokio::test]
    async fn tvdb_fetch_details_movie_tolerates_null_list_fields() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/12345/extended"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "name": "Inception",
                    "year": "2010",
                    "runtime": 148,
                    "image": "https://artworks.thetvdb.com/poster.jpg",
                    "score": 8.4,
                    "contentRatings": null,
                    "genres": null,
                    "characters": null
                },
                "status": "success"
            })))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tvdb-movie-12345")
            .await
            .expect("fetch_details should succeed with null list fields");

        assert_eq!(meta.title, "Inception");
        assert_eq!(meta.content_rating, None);
        assert!(meta.genres.is_empty());
        assert!(meta.cast.is_empty());
    }

    #[tokio::test]
    async fn tvdb_fetch_details_tv_returns_full_metadata() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/series/67890/extended"))
            .and(query_param("meta", "episodes"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(series_detail_body()))
            .mount(&server)
            .await;

        // Season trailers are on the per-season extended record, not the
        // series response — one `seasons/{id}/extended` call per season.
        Mock::given(method("GET"))
            .and(path("/v4/seasons/1/extended"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "id": 1,
                    "number": 1,
                    "trailers": [
                        {"id": 5555, "name": "Season 1 Trailer",
                         "url": "https://www.youtube.com/watch?v=breakingbad",
                         "language": "eng", "runtime": 120}
                    ]
                }
            })))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tvdb-tv-67890")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tvdb-tv-67890");
        assert_eq!(meta.title, "Breaking Bad");
        assert_eq!(meta.year, Some(2008));
        assert_eq!(meta.media_type, ProviderMediaType::Tv);
        assert_eq!(meta.runtime, Some(47));
        assert_eq!(meta.content_rating.as_deref(), Some("TV-MA"));
        assert_eq!(meta.release_date.as_deref(), Some("2008-01-20"));
        // Issue 13: TVDb's `score` is a relevance signal, not a /10 rating —
        // it must never populate `vote_average` (the series `score` stays as
        // the popularity signal on `ProviderMetadata::score`).
        assert_eq!(meta.vote_average, None);
        assert_eq!(meta.provider, "tvdb");
        assert_eq!(meta.slug.as_deref(), Some("breaking-bad"));

        // remoteIds (IMDB + TheMovieDB.com) must be captured for the registry.
        assert_eq!(
            meta.remote_ids,
            vec![
                crate::ProviderRemoteId {
                    source: "IMDB".to_owned(),
                    id: "tt0903747".to_owned(),
                },
                crate::ProviderRemoteId {
                    source: "TheMovieDB.com".to_owned(),
                    id: "1396".to_owned(),
                },
            ]
        );

        // Episodes must ride along with their season (one season, one episode).
        assert_eq!(meta.seasons.len(), 1);
        assert_eq!(meta.seasons[0].episodes.len(), 1);
        let ep = &meta.seasons[0].episodes[0];
        assert_eq!(ep.season_number, 1);
        assert_eq!(ep.episode_number, 1);
        assert_eq!(ep.name.as_deref(), Some("Pilot"));
        assert_eq!(ep.air_date.as_deref(), Some("2008-01-20"));
        assert_eq!(ep.absolute_number, Some(1));
        assert_eq!(ep.provider_id.as_deref(), Some("101"));

        // Season-1 trailer from the per-season extended fan-out (seasons are
        // first-class).
        assert_eq!(meta.seasons[0].trailers.len(), 1);
        assert_eq!(
            meta.seasons[0].trailers[0].name.as_deref(),
            Some("Season 1 Trailer")
        );
        assert_eq!(
            meta.seasons[0].trailers[0].url.as_deref(),
            Some("https://www.youtube.com/watch?v=breakingbad")
        );
        assert_eq!(
            meta.seasons[0].trailers[0].provider_id.as_deref(),
            Some("5555")
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_details_movie_harvests_backdrop_artwork() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/12345/extended"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_detail_body()))
            .mount(&server)
            .await;

        // The artwork-type map (id → name) is fetched once and cached — never
        // once per artwork record.
        Mock::given(method("GET"))
            .and(path("/v4/artwork/types"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(artwork_types_body()))
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/12345/artworks"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(artworks_body()))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tvdb-movie-12345")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tvdb-movie-12345");
        assert_eq!(meta.title, "Inception");

        // Poster + backdrop harvested from `movies/{id}/artworks`; the banner
        // (unknown type id 3) is dropped — keeps only what we display.
        assert_eq!(meta.images.len(), 2);
        assert_eq!(
            meta.images[0],
            crate::ProviderImage {
                url: "https://artworks.thetvdb.com/poster.jpg".to_owned(),
                image_type: Some("poster".to_owned()),
                width: Some(500),
                height: Some(750),
                language: Some("eng".to_owned()),
                score: Some(7.0),
            }
        );
        assert_eq!(
            meta.images[1],
            crate::ProviderImage {
                url: "https://artworks.thetvdb.com/backdrop.jpg".to_owned(),
                image_type: Some("backdrop".to_owned()),
                width: Some(1920),
                height: Some(1080),
                language: Some("eng".to_owned()),
                score: Some(9.5),
            }
        );
        assert!(
            meta.images.iter().all(|i| !i.url.contains("banner")),
            "banner artwork must be skipped"
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_details_series_harvests_backdrop_artwork() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/series/67890/extended"))
            .and(query_param("meta", "episodes"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(series_detail_body()))
            .mount(&server)
            .await;

        // Season trailers live on the per-season extended record — same mock
        // as `tvdb_fetch_details_tv_returns_full_metadata` so the fan-out
        // gets a real response (it is lenient either way).
        Mock::given(method("GET"))
            .and(path("/v4/seasons/1/extended"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "id": 1,
                    "number": 1,
                    "trailers": [
                        {"id": 5555, "name": "Season 1 Trailer",
                         "url": "https://www.youtube.com/watch?v=breakingbad",
                         "language": "eng", "runtime": 120}
                    ]
                }
            })))
            .mount(&server)
            .await;

        // The artwork-type map is fetched once across the whole details fetch
        // and cached for subsequent items.
        Mock::given(method("GET"))
            .and(path("/v4/artwork/types"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(artwork_types_body()))
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v4/series/67890/artworks"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(artworks_body()))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tvdb-tv-67890")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tvdb-tv-67890");
        assert_eq!(meta.title, "Breaking Bad");
        assert_eq!(meta.media_type, ProviderMediaType::Tv);

        // Poster + backdrop harvested from `series/{id}/artworks`; the banner
        // (unknown type id 3) is dropped.
        assert_eq!(meta.images.len(), 2);
        assert_eq!(
            meta.images[0],
            crate::ProviderImage {
                url: "https://artworks.thetvdb.com/poster.jpg".to_owned(),
                image_type: Some("poster".to_owned()),
                width: Some(500),
                height: Some(750),
                language: Some("eng".to_owned()),
                score: Some(7.0),
            }
        );
        assert_eq!(
            meta.images[1],
            crate::ProviderImage {
                url: "https://artworks.thetvdb.com/backdrop.jpg".to_owned(),
                image_type: Some("backdrop".to_owned()),
                width: Some(1920),
                height: Some(1080),
                language: Some("eng".to_owned()),
                score: Some(9.5),
            }
        );
        assert!(
            meta.images.iter().all(|i| !i.url.contains("banner")),
            "banner artwork must be skipped"
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_details_returns_not_found_for_unknown_id() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/99999999/extended"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;

        let err = provider
            .fetch_details("tvdb-movie-99999999")
            .await
            .expect_err("should error on unknown ID");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg == "tvdb-movie-99999999"),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_details_returns_not_found_for_malformed_provider_id() {
        let (_, provider) = mock_setup().await;

        // An unrecognised prefix — no HTTP request should be made.
        let err = provider
            .fetch_details("not-a-tvdb-id")
            .await
            .expect_err("should error on unknown prefix");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg == "not-a-tvdb-id"),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_details_tv_harvests_people_remote_ids() {
        let (server, provider) = mock_setup().await;

        // Series with two cast members; one has a duplicate peopleId to prove
        // the dedupe (one `/people/{id}/extended` call per distinct person).
        Mock::given(method("GET"))
            .and(path("/v4/series/67890/extended"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "name": "Breaking Bad",
                    "year": "2008",
                    "genres": [
                        {"id": 18, "name": "Drama"}
                    ],
                    "characters": [
                        {"peopleId": 10, "personName": "Bryan Cranston", "name": "Walter White"},
                        {"peopleId": 11, "personName": "Aaron Paul", "name": "Jesse Pinkman"},
                        {"peopleId": 10, "personName": "Bryan Cranston", "name": "Walter White"}
                    ]
                },
                "status": "success"
            })))
            .mount(&server)
            .await;

        // Person-extended records carry the cross-provider remoteIds (IMDb).
        Mock::given(method("GET"))
            .and(path("/v4/people/10/extended"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "remoteIds": [
                        {"id": "tt0903747", "type": 2, "sourceName": "IMDB"}
                    ]
                },
                "status": "success"
            })))
            .mount(&server)
            .await;

        // Person 11 is NOT mocked → the lenient path leaves its ids empty.

        let meta = provider
            .fetch_details("tvdb-tv-67890")
            .await
            .expect("fetch_details should succeed");

        // Same person appears twice (id 10) — both carry the IMDb id.
        assert_eq!(meta.cast.len(), 3);
        assert_eq!(
            meta.cast[0].remote_ids,
            vec![crate::ProviderRemoteId {
                source: "IMDB".to_owned(),
                id: "tt0903747".to_owned(),
            }]
        );
        assert_eq!(meta.cast[2].remote_ids, meta.cast[0].remote_ids);
        // Unmocked person → empty remote_ids, not an error.
        assert!(meta.cast[1].remote_ids.is_empty());
        // Genre construction is unchanged (no cross-provider ids).
        assert_eq!(meta.genres.len(), 1);
        assert!(meta.genres[0].remote_ids.is_empty());
    }

    // -- token refresh tests ------------------------------------------------

    #[tokio::test]
    async fn tvdb_auto_token_refresh_on_expired_token() {
        let (server, provider) = mock_setup().await;

        // First request uses the initial token and gets 401.
        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;

        // The auto-refresh should POST to /login for a new token.
        Mock::given(method("POST"))
            .and(path("/v4/login"))
            .respond_with(ResponseTemplate::new(200).set_body_json(login_success_body()))
            .mount(&server)
            .await;

        // The retry with the new token should succeed.
        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Inception"))
            .and(header(
                "Authorization",
                "Bearer eyJhbGciOiJIUzI1NiJ9.test-token",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect("search should succeed after auto-refresh");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tvdb-movie-12345");
    }

    // -- trait-object tests -------------------------------------------------

    #[tokio::test]
    async fn tvdb_search_through_trait_object_works() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Inception"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_search_body()))
            .mount(&server)
            .await;

        let trait_obj: Box<dyn MatchProvider> = Box::new(provider);

        let results = trait_obj
            .search("Inception", &LibraryType::Movie)
            .await
            .expect("search through trait object should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Inception");
        assert_eq!(results[0].provider_id, "tvdb-movie-12345");
    }

    #[tokio::test]
    async fn tvdb_fetch_details_through_trait_object_works() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/12345/extended"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_detail_body()))
            .mount(&server)
            .await;

        let trait_obj: Box<dyn MatchProvider> = Box::new(provider);

        let meta = trait_obj
            .fetch_details("tvdb-movie-12345")
            .await
            .expect("fetch_details through trait object should succeed");

        assert_eq!(meta.title, "Inception");
        assert_eq!(meta.year, Some(2010));
        assert_eq!(meta.content_rating.as_deref(), Some("PG-13"));
    }
}
