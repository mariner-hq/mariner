//! Local artwork cache — the fetch-through proxy behind the image
//! routes and the enrichment prefetch hook.
//!
//! The DB image rows are the source of truth (origin URLs); the cache is
//! derived data at the deterministic path `{cache_dir}/{subject_id}/{kind}`.
//! A cache hit serves the file; a miss fetches the origin URL (bounded by a
//! semaphore, reusing the shared `HttpClient`), stores it, and marks the row
//! cached via the WriteActor.

use crate::{ImageId, ItemId, PersonId, SeasonId, ShowId};
use mariner_db::models::media_image::{self, MediaImage};
use mariner_db::models::{person, tv_season, tv_show};
use mariner_db::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use mariner_providers::HttpClient;
use sqlx::SqlitePool;
use std::path::PathBuf;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Semaphore;

/// Hard cap on an origin image body. Artwork is displayed at card/hero sizes;
/// 10 MiB is already far above any legitimate poster/backdrop and prevents an
/// origin (or a redirect to one) from streaming an unbounded body into memory
/// or the cache.
const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;

/// Errors resolving artwork through the image cache.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ImageServiceError {
    /// No artwork row and no origin fallback for this subject/kind.
    #[error("no artwork of kind '{kind}' for {subject_type} '{subject_id}'")]
    NotFound {
        subject_type: &'static str,
        subject_id: String,
        kind: String,
    },
    /// The origin fetch failed (offline / provider error) and there is no
    /// cached copy to fall back on.
    #[error("failed to fetch origin artwork '{url}': {detail}")]
    FetchFailed { url: String, detail: String },
    /// The origin responded but with a non-image content type — never cache
    /// (or serve) something that is not an image.
    #[error("origin returned non-image content type for '{url}': {content_type}")]
    NotAnImage { url: String, content_type: String },
    /// The shared HTTP client could not be constructed (TLS backend failure).
    #[error("image service HTTP client failed to build: {0}")]
    Client(String),
    #[error("repository error: {0}")]
    Repository(#[from] mariner_db::models::error::ModelError),
    #[error("write-actor error: {0}")]
    Write(String),
}

/// A resolvable cached image — ready to serve.
#[derive(Debug)]
pub struct CachedImage {
    /// Path to the cached file on disk.
    pub path: PathBuf,
    /// Content-type recorded when the file was cached.
    pub content_type: String,
}

/// The outcome of resolving one artwork kind.
#[derive(Debug)]
pub enum ImageResolution {
    /// Serve these bytes (cache hit, or a miss that was just filled).
    Cached(CachedImage),
    /// No cached bytes — the caller should redirect here (the origin URL).
    /// Covers: caching disabled, an origin fetch that failed (offline — the
    /// browser fails the same way it would have on the hotlinked URL), or an
    /// artwork URL that could not be materialized on this serve.
    Redirect(String),
    /// Neither cached bytes nor any origin URL exists.
    NotFound,
}

/// The fetch-through artwork cache.
#[derive(Clone)]
pub struct ImageService {
    pool: SqlitePool,
    cache_dir: PathBuf,
    enabled: bool,
    /// Apply the outbound SSRF guard (production only; tests target loopback).
    ssrf_guard: bool,
    client: HttpClient,
    semaphore: Arc<Semaphore>,
    write_actor: Option<WriteActorHandle>,
}

impl ImageService {
    /// Build the service. Fails only when the shared HTTP client cannot be
    /// constructed (TLS backend failure — the process is unusable anyway).
    pub fn new(
        pool: SqlitePool,
        cache_dir: PathBuf,
        enabled: bool,
        max_concurrent_downloads: usize,
    ) -> Result<Self, ImageServiceError> {
        let client = mariner_providers::http_client::build_image_http_client()
            .map_err(|e| ImageServiceError::Client(e.to_string()))?;
        Ok(Self {
            pool,
            cache_dir,
            enabled,
            ssrf_guard: true,
            client,
            semaphore: Arc::new(Semaphore::new(max_concurrent_downloads.max(1))),
            write_actor: None,
        })
    }

    /// The pool — exposed for the library-grant gate in the API layer.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Attach the WriteActor for cache-state updates.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Test constructor: no-proxy HTTP client (wiremock origin) + explicit
    /// cache dir + explicit `enabled` switch, so tests cover both the cached
    /// and hotlink paths without env-var surprises.
    #[cfg(any(test, feature = "test-utils"))]
    pub fn new_for_test(pool: SqlitePool, cache_dir: PathBuf, enabled: bool) -> Self {
        let client = mariner_providers::http_client::build_test_http_client();
        Self {
            pool,
            cache_dir,
            enabled,
            ssrf_guard: false,
            client,
            semaphore: Arc::new(Semaphore::new(4)),
            write_actor: None,
        }
    }

    // -- per-subject resolution ------------------------------------------------

    /// Resolve a media item's artwork kind (poster / backdrop / still).
    ///
    /// Episodes carry their (landscape) still in `poster_url`, so a missing
    /// `poster` row falls back to the `still` kind before giving up. The
    /// fallback chain is: artwork row → effective metadata (override-aware) →
    /// for backdrops, chain to the poster route (which itself chains to the
    /// still) so the hero wash always resolves to something.
    pub async fn resolve_item(
        &self,
        item_id: &ItemId,
        kind: &str,
    ) -> Result<ImageResolution, ImageServiceError> {
        let row = media_image::find_best_item_kind(&self.pool, item_id.clone(), kind).await?;
        let row = match row {
            Some(r) => Some(r),
            None if kind == "poster" => {
                media_image::find_best_item_kind(&self.pool, item_id.clone(), "still").await?
            }
            None => None,
        };
        // Override-merged art wins over cached provider art: a promoted
        // variant (art picker) redirects here to its origin URL. Overrides
        // alone decide that — the `media_metadata` row is only read on the
        // no-row fallback path, so cache hits never pay for a second query.
        let overrides = mariner_db::models::metadata_override::find_by_media_item_id(
            &self.pool,
            item_id.clone(),
        )
        .await?;
        let mut override_poster: Option<String> = None;
        let mut override_backdrop: Option<String> = None;
        for ov in &overrides {
            match ov.field_name.as_str() {
                "poster_url" => override_poster = Some(ov.override_value.clone()),
                "backdrop_url" => override_backdrop = Some(ov.override_value.clone()),
                _ => {}
            }
        }
        let effective_url = match kind {
            "poster" => override_poster.as_deref(),
            "backdrop" => override_backdrop.as_deref(),
            _ => None,
        };
        if let (Some(row), Some(url)) = (row.as_ref(), effective_url)
            && row.url != url
        {
            return Ok(ImageResolution::Redirect(url.to_owned()));
        }
        // No row: fall back to the stored (override-aware) poster/backdrop
        // columns (items whose artwork predates provider artwork rows).
        let fallback = match row {
            Some(_) => None,
            None => {
                let metadata = mariner_db::models::media_metadata::find_optional_by_media_item_id(
                    &self.pool,
                    item_id.clone(),
                )
                .await?;
                let poster = override_poster
                    .as_deref()
                    .or(metadata.as_ref().and_then(|m| m.poster_url.as_deref()));
                let backdrop = override_backdrop
                    .as_deref()
                    .or(metadata.as_ref().and_then(|m| m.backdrop_url.as_deref()));
                origin_for_kind(Some((poster, backdrop)), kind)
            }
        };
        // No backdrop anywhere — no row AND no stored/or override URL: chain
        // to the poster route (poster → still → origin) so a backdrop URL
        // always resolves instead of 404-ing. A backdrop ROW must fall
        // through to `resolve` (cache/fetch-through), never chain — fallback
        // is None whenever a row exists, so the row check is the guard.
        if kind == "backdrop" && row.is_none() && fallback.is_none() {
            return Ok(ImageResolution::Redirect(format!(
                "/api/v1/items/{}/images/poster",
                item_id
            )));
        }
        self.resolve(
            row,
            kind,
            fallback,
            "item",
            item_id.as_str(),
            TableName::MediaItemImages,
        )
        .await
    }

    /// Resolve a show's artwork kind.
    pub async fn resolve_show(
        &self,
        show_id: &ShowId,
        kind: &str,
    ) -> Result<ImageResolution, ImageServiceError> {
        let row = media_image::find_best_show_kind(&self.pool, show_id.clone(), kind).await?;
        let fallback = match row {
            Some(_) => None,
            None => {
                let show = match tv_show::find_by_id(&self.pool, show_id.clone()).await {
                    Ok(s) => Some(s),
                    Err(mariner_db::models::error::ModelError::TvShowNotFound(_)) => None,
                    Err(e) => return Err(e.into()),
                };
                origin_for_kind(
                    show.as_ref()
                        .map(|s| (s.poster_url.as_deref(), s.backdrop_url.as_deref())),
                    kind,
                )
            }
        };
        // No backdrop anywhere — no row AND no stored URL: chain to the
        // poster route so the hero wash always resolves (poster → origin)
        // instead of 404-ing. A backdrop ROW falls through to `resolve`
        // (fallback is None whenever a row exists, so the row check guards).
        if kind == "backdrop" && row.is_none() && fallback.is_none() {
            return Ok(ImageResolution::Redirect(format!(
                "/api/v1/shows/{}/images/poster",
                show_id
            )));
        }
        self.resolve(
            row,
            kind,
            fallback,
            "show",
            show_id.as_str(),
            TableName::TvShowImages,
        )
        .await
    }

    /// Resolve a season's artwork kind.
    pub async fn resolve_season(
        &self,
        season_id: &SeasonId,
        kind: &str,
    ) -> Result<ImageResolution, ImageServiceError> {
        let row = media_image::find_best_season_kind(&self.pool, season_id.clone(), kind).await?;
        let fallback = match row {
            Some(_) => None,
            None => {
                let season = match tv_season::find_by_id(&self.pool, season_id.clone()).await {
                    Ok(s) => Some(s),
                    Err(mariner_db::models::error::ModelError::TvSeasonNotFound(_)) => None,
                    Err(e) => return Err(e.into()),
                };
                origin_for_kind(
                    season
                        .as_ref()
                        .map(|s| (s.poster_url.as_deref(), s.backdrop_url.as_deref())),
                    kind,
                )
            }
        };
        // No backdrop anywhere — no row AND no stored URL: chain to the
        // poster route so the hero wash always resolves (poster → origin)
        // instead of 404-ing. A backdrop ROW falls through to `resolve`
        // (fallback is None whenever a row exists, so the row check guards).
        if kind == "backdrop" && row.is_none() && fallback.is_none() {
            return Ok(ImageResolution::Redirect(format!(
                "/api/v1/seasons/{}/images/poster",
                season_id
            )));
        }
        self.resolve(
            row,
            kind,
            fallback,
            "season",
            season_id.as_str(),
            TableName::TvSeasonImages,
        )
        .await
    }

    // -- shared resolution ----------------------------------------------------

    /// Resolve a person's headshot through the cache.
    ///
    /// The headshot row is authoritative; when no row exists yet (a person
    /// seeded before the people image table, or never reconciled), the
    /// person's stored `headshot_url` column is materialized into a row on
    /// first serve (or becomes the redirect target when the cache is off).
    pub async fn resolve_person(
        &self,
        person_id: &PersonId,
    ) -> Result<ImageResolution, ImageServiceError> {
        let row =
            media_image::find_best_person_kind(&self.pool, person_id.clone(), "headshot").await?;
        let fallback = match row {
            Some(_) => None,
            None => match person::find_by_id(&self.pool, person_id.clone()).await {
                Ok(p) => p.headshot_url,
                Err(mariner_db::models::error::ModelError::PersonNotFound(_)) => None,
                Err(e) => return Err(e.into()),
            },
        };
        self.resolve(
            row,
            "headshot",
            fallback,
            "person",
            person_id.as_str(),
            TableName::PeopleImages,
        )
        .await
    }

    /// Resolve a specific variant row (the art picker's thumbnails and the
    /// promote flow) — the row is authoritative: no kind fallback chain, no
    /// redirect to the origin on miss (the variant either caches or 404s).
    pub async fn resolve_variant(
        &self,
        item_id: &ItemId,
        image_id: &crate::ImageId,
    ) -> Result<ImageResolution, ImageServiceError> {
        let row =
            media_image::find_by_id_and_item(&self.pool, image_id.clone(), item_id.clone()).await?;
        let Some(row) = row else {
            return Err(ImageServiceError::NotFound {
                subject_type: "item",
                subject_id: item_id.to_string(),
                kind: "variant".to_owned(),
            });
        };
        let kind = row.kind.clone();
        self.resolve(
            Some(row),
            &kind,
            None,
            "item",
            item_id.as_str(),
            TableName::MediaItemImages,
        )
        .await
    }

    /// A media item's variant row by row id — the select route loads it to
    /// learn the kind + origin URL before writing the override.
    pub async fn variant(
        &self,
        item_id: &ItemId,
        image_id: &crate::ImageId,
    ) -> Result<Option<MediaImage>, ImageServiceError> {
        Ok(media_image::find_by_id_and_item(&self.pool, image_id.clone(), item_id.clone()).await?)
    }

    /// All of a media item's artwork variants, each paired with whether it is
    /// the current effective art for its kind: a promoted variant (metadata
    /// override) is selected even when it is not the provider's best-of-kind
    /// row; without an override, the best-of-kind row is what the detail pages
    /// serve and is selected by default.
    pub async fn variants(
        &self,
        item_id: &ItemId,
    ) -> Result<Vec<(MediaImage, bool)>, ImageServiceError> {
        let rows = media_image::find_by_item_id(&self.pool, item_id.clone()).await?;
        // Overrides decide the highlight — the promoted variant's origin URL
        // (same overrides-only read as `resolve_item`, no metadata query).
        let overrides = mariner_db::models::metadata_override::find_by_media_item_id(
            &self.pool,
            item_id.clone(),
        )
        .await?;
        let mut override_poster: Option<String> = None;
        let mut override_backdrop: Option<String> = None;
        for ov in &overrides {
            match ov.field_name.as_str() {
                "poster_url" => override_poster = Some(ov.override_value.clone()),
                "backdrop_url" => override_backdrop = Some(ov.override_value.clone()),
                _ => {}
            }
        }
        let mut best_by_kind: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        for kind in ["poster", "backdrop", "still"] {
            if let Some(best) =
                media_image::find_best_item_kind(&self.pool, item_id.clone(), kind).await?
            {
                best_by_kind.insert(kind.to_owned(), best.id.to_string());
            }
        }
        Ok(rows
            .into_iter()
            .map(|row| {
                let override_url = match row.kind.as_str() {
                    "poster" => override_poster.as_deref(),
                    "backdrop" => override_backdrop.as_deref(),
                    _ => None,
                };
                let selected = match override_url {
                    Some(url) => url == row.url,
                    None => best_by_kind
                        .get(&row.kind)
                        .map(|best| best == &row.id.to_string())
                        .unwrap_or(false),
                };
                (row, selected)
            })
            .collect())
    }

    /// Resolve one artwork kind to bytes (filling the cache on miss) or a
    /// redirect target.
    async fn resolve(
        &self,
        row: Option<MediaImage>,
        kind: &str,
        fallback: Option<String>,
        subject_type: &'static str,
        subject_id: &str,
        table: TableName,
    ) -> Result<ImageResolution, ImageServiceError> {
        let Some(image) = row else {
            // No artwork row: the subject's artwork exists only in its stored
            // URL columns (`poster_url` / `backdrop_url`). With the cache on
            // (and a write actor to record state), materialize an artwork row
            // and fill it like any other miss — a bare redirect would hit the
            // origin WAN URL on every view and never become local. Otherwise
            // redirect to the origin (the browser hotlink). An
            // empty/whitespace URL means "no image" — never redirect to it
            // (Issue 11: it would origin-fetch the empty URL).
            let url = match fallback.as_deref().map(str::trim) {
                Some(url) if !url.is_empty() => url,
                _ => {
                    return Err(ImageServiceError::NotFound {
                        subject_type,
                        subject_id: subject_id.to_owned(),
                        kind: kind.to_owned(),
                    });
                }
            };
            if !self.enabled {
                return Ok(ImageResolution::Redirect(url.to_owned()));
            }
            let Some(wa) = &self.write_actor else {
                return Ok(ImageResolution::Redirect(url.to_owned()));
            };
            let image_id =
                match media_image::materialize_stored_artwork(wa, table, subject_id, kind, url)
                    .await
                {
                    Ok(id) => id,
                    Err(e) => {
                        tracing::warn!(
                            %subject_id,
                            %kind,
                            error = %e,
                            "stored artwork row not materialized; serving the redirect"
                        );
                        return Ok(ImageResolution::Redirect(url.to_owned()));
                    }
                };
            // The fresh row is uncached: fill it, degrading to the hotlink
            // when the origin is unreachable from this server (the browser
            // may still reach it).
            let path = self
                .cache_dir
                .join(subject_id)
                .join(kind)
                .join(image_id.to_string());
            return self
                .fetch_from_origin(path, table, &image_id, url, None, true)
                .await;
        };

        // An empty/whitespace origin URL means "no image" (e.g. TVDb people
        // without photos seed `url = ""`) — never origin-fetch or redirect
        // to it, regardless of cache/disabled state.
        if image.url.trim().is_empty() {
            return Err(ImageServiceError::NotFound {
                subject_type,
                subject_id: subject_id.to_owned(),
                kind: kind.to_owned(),
            });
        }

        // Per-row cache path: {cache_dir}/{subject_id}/{kind}/{image_id}. The
        // row id disambiguates variants of the same kind (the art picker serves
        // every poster/backdrop through this route, and two rows must never
        // share one file). The per-subject directory stays the CacheCleaner unit.
        let path = self
            .cache_dir
            .join(subject_id)
            .join(kind)
            .join(image.id.to_string());
        let cached =
            image.cached_at.is_some() && tokio::fs::try_exists(&path).await.unwrap_or(false);

        if cached {
            let content_type = image
                .content_type
                .clone()
                .unwrap_or_else(|| "image/jpeg".to_owned());
            return Ok(ImageResolution::Cached(CachedImage { path, content_type }));
        }

        if !self.enabled {
            return Ok(ImageResolution::Redirect(image.url));
        }

        // Cache miss: fetch the origin under the semaphore. Re-check after
        // acquiring — a concurrent request may have filled the cache while we
        // waited (bounded double-fetch, never unbounded). Provider rows fail
        // loudly on an unreachable origin; stored-artwork rows degrade to the
        // hotlink (handled by the caller's `degrade_to_redirect`).
        self.fetch_from_origin(
            path,
            table,
            &image.id,
            &image.url,
            image.content_type.clone(),
            false,
        )
        .await
    }

    /// Fetch an origin artwork into the cache and serve the bytes: acquire
    /// the fetch semaphore, re-check the file (a concurrent request may have
    /// filled it while we waited), download, write via tmp+rename, and mark
    /// the row cached through the WriteActor. `degrade_to_redirect` turns an
    /// unreachable-origin connection failure into a hotlink redirect instead
    /// of an error (the requesting browser may reach the origin even when
    /// this server cannot).
    async fn fetch_from_origin(
        &self,
        path: PathBuf,
        table: TableName,
        image_id: &ImageId,
        url: &str,
        content_type_hint: Option<String>,
        degrade_to_redirect: bool,
    ) -> Result<ImageResolution, ImageServiceError> {
        let _permit =
            self.semaphore
                .acquire()
                .await
                .map_err(|_| ImageServiceError::FetchFailed {
                    url: url.to_owned(),
                    detail: "semaphore closed".to_owned(),
                })?;
        if tokio::fs::try_exists(&path).await.unwrap_or(false) {
            // A concurrent request may have filled the cache while we waited —
            // its write-actor content-type update may not have landed yet, so
            // re-read the row (the pre-semaphore snapshot can predate the fill).
            let content_type = self
                .fresh_content_type(table, image_id)
                .await?
                .or(content_type_hint)
                .unwrap_or_else(|| "image/jpeg".to_owned());
            return Ok(ImageResolution::Cached(CachedImage { path, content_type }));
        }

        // Never fetch a private/loopback origin (SSRF guard); refuse rather
        // than redirect. Disabled in tests, whose wiremock origin is loopback.
        if self.ssrf_guard {
            match reqwest::Url::parse(url) {
                Ok(parsed)
                    if mariner_providers::net_safety::check_ssrf_safe(&parsed)
                        .await
                        .is_ok() => {}
                // Blocked or unparseable origin: refuse rather than 302 the
                // client at a private/loopback URL (which would be browser-side
                // SSRF) or at something we cannot validate.
                _ => return Ok(ImageResolution::NotFound),
            }
        }
        let mut response = match self.client.get(url).send().await {
            Ok(response) => response,
            Err(_e) if degrade_to_redirect => return Ok(ImageResolution::Redirect(url.to_owned())),
            Err(e) => {
                return Err(ImageServiceError::FetchFailed {
                    url: url.to_owned(),
                    detail: e.to_string(),
                });
            }
        };
        if !response.status().is_success() {
            return Ok(ImageResolution::Redirect(url.to_owned()));
        }
        if response
            .content_length()
            .is_some_and(|len| len > MAX_IMAGE_BYTES)
        {
            return Ok(ImageResolution::NotFound);
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .unwrap_or_else(|| "image/jpeg".to_owned());
        if !content_type.starts_with("image/") {
            return Err(ImageServiceError::NotAnImage {
                url: url.to_owned(),
                content_type,
            });
        }
        let mut bytes = Vec::with_capacity(
            response.content_length().unwrap_or(0).min(MAX_IMAGE_BYTES) as usize,
        );
        while let Some(chunk) =
            response
                .chunk()
                .await
                .map_err(|e| ImageServiceError::FetchFailed {
                    url: url.to_owned(),
                    detail: e.to_string(),
                })?
        {
            if bytes.len() as u64 + chunk.len() as u64 > MAX_IMAGE_BYTES {
                return Ok(ImageResolution::NotFound);
            }
            bytes.extend_from_slice(&chunk);
        }

        // Write the file (tmp + rename so a concurrent reader never sees a
        // half-written image), then mark the row cached through the WriteActor.
        if let Some(parent) = path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        tokio::fs::write(&tmp, &bytes)
            .await
            .map_err(|e| ImageServiceError::FetchFailed {
                url: url.to_owned(),
                detail: format!("cache write failed: {e}"),
            })?;
        if let Err(e) = tokio::fs::rename(&tmp, &path).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(ImageServiceError::FetchFailed {
                url: url.to_owned(),
                detail: format!("cache rename failed: {e}"),
            });
        }

        let now = crate::util::now_secs().unwrap_or(0);
        if let Some(wa) = &self.write_actor {
            let result = wa
                .update(
                    WritePriority::Low,
                    table,
                    vec!["content_type", "cached_at", "cached_size", "updated_at"],
                    vec![
                        SqlValue::text(&content_type),
                        SqlValue::integer(now),
                        SqlValue::integer(bytes.len() as i64),
                        SqlValue::integer(now),
                    ],
                    vec!["id"],
                    vec![SqlValue::text(image_id.to_string())],
                )
                .await;
            if let Err(e) = result {
                tracing::warn!(url = %url, error = %e, "image cache-state update failed (file still served)");
            }
        }

        Ok(ImageResolution::Cached(CachedImage { path, content_type }))
    }

    /// Re-read a cached row's content-type by table + row id — after a
    /// concurrent fill, the pre-semaphore snapshot may predate the filler's
    /// write-actor update (narrow race: correct bytes, possibly stale label).
    async fn fresh_content_type(
        &self,
        table: TableName,
        image_id: &crate::ImageId,
    ) -> Result<Option<String>, ImageServiceError> {
        Ok(media_image::find_content_type(&self.pool, table, image_id.clone()).await?)
    }
}

/// The origin URL to redirect to for a kind, from the subject's stored columns.
/// `poster` → `poster_url`; `backdrop` → `backdrop_url`; `still` → `poster_url`
/// (episodes keep their still in the poster column).
fn origin_for_kind(urls: Option<(Option<&str>, Option<&str>)>, kind: &str) -> Option<String> {
    let (poster, backdrop) = urls?;
    match kind {
        "poster" | "still" => poster.map(str::to_owned),
        "backdrop" => backdrop.map(str::to_owned),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ImageId;
    use crate::test_support::{
        TestDb, insert_media_metadata, now_secs, seed_item_image, seed_item_image_scored,
        seed_item_with_stored_poster, seed_library, seed_media_item, seed_media_metadata,
        seed_metadata_override, seed_person, seed_person_image, seed_person_with_headshot,
        seed_tv_show, test_db,
    };
    use mariner_db::models::library::LibraryType;
    use mariner_db::models::media_metadata::NewMediaMetadata;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// Bytes the wiremock origin serves — distinguishable from anything the
    /// service could synthesize.
    const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\nmariner-artwork-test";
    /// Path the origin mock is mounted at; the image row's `url` is
    /// `server.uri + ORIGIN_PATH`.
    const ORIGIN_PATH: &str = "/artwork/poster.png";

    /// Start a wiremock origin serving [`PNG_BYTES`] as `image/png`, expected
    /// to receive exactly `calls` requests (verified on server shutdown).
    async fn mock_png_origin(calls: u64) -> (MockServer, String) {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(ORIGIN_PATH))
            .respond_with(ResponseTemplate::new(200).set_body_raw(PNG_BYTES.to_vec(), "image/png"))
            .expect(calls)
            .mount(&server)
            .await;
        let origin = format!("{}{}", server.uri(), ORIGIN_PATH);
        (server, origin)
    }

    /// Seed a library + item + metadata row (poster/backdrop URL all NULL).
    async fn seed_item(db: &TestDb) -> ItemId {
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        seed_media_metadata(&db.handle, &item.id, "Example Title").await;
        item.id
    }

    #[tokio::test]
    async fn cache_miss_fills_cache_and_serves_without_refetching() {
        let (_server, origin) = mock_png_origin(1).await;
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true)
                .with_write_actor(db.handle.clone());

        let item_id = seed_item(&db).await;
        seed_item_image(&db.handle, &item_id, "poster", &origin).await;

        // First resolution is a cache miss: fetch from the origin, write the
        // file, mark the row cached, and serve the bytes.
        let cached = match service
            .resolve_item(&item_id, "poster")
            .await
            .expect("resolve")
        {
            ImageResolution::Cached(c) => c,
            other => panic!("expected Cached, got {other:?}"),
        };
        assert_eq!(cached.content_type, "image/png");
        // Per-row cache path: {cache_dir}/{item_id}/{kind}/{row_id}.
        assert!(
            cached
                .path
                .starts_with(cache_dir.path().join(item_id.to_string()).join("poster"))
        );
        assert_eq!(
            tokio::fs::read(&cached.path)
                .await
                .expect("read cached file"),
            PNG_BYTES
        );

        // Second resolution is a cache hit — the origin is not contacted again
        // (the mock expects exactly one request, verified on shutdown).
        let cached = match service
            .resolve_item(&item_id, "poster")
            .await
            .expect("resolve again")
        {
            ImageResolution::Cached(c) => c,
            other => panic!("expected Cached, got {other:?}"),
        };
        assert_eq!(
            tokio::fs::read(&cached.path)
                .await
                .expect("read cached file again"),
            PNG_BYTES
        );
    }

    #[tokio::test]
    async fn stored_poster_without_row_fills_and_caches_on_first_serve() {
        // Subject whose artwork lives only in the metadata `poster_url`
        // column (no `media_item_images` row) — these used to 302 to the
        // origin on EVERY view and never became local. The first serve must
        // materialize an artwork row and fill the cache instead.
        let (_server, origin) = mock_png_origin(1).await;
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true)
                .with_write_actor(db.handle.clone());

        let item_id = seed_item_with_stored_poster(&db.handle, "Example Title", &origin).await;

        let cached = match service
            .resolve_item(&item_id, "poster")
            .await
            .expect("resolve")
        {
            ImageResolution::Cached(c) => c,
            other => panic!("expected Cached (self-heal), got {other:?}"),
        };
        assert_eq!(cached.content_type, "image/png");
        assert_eq!(
            tokio::fs::read(&cached.path)
                .await
                .expect("read cached file"),
            PNG_BYTES
        );

        // A stored-artwork row now exists and is cached; the second serve is
        // a cache hit (the mock expects exactly one origin request).
        let row = mariner_db::models::media_image::find_best_item_kind(
            &db.pool,
            item_id.clone(),
            "poster",
        )
        .await
        .expect("find materialized row")
        .expect("row materialized");
        assert_eq!(row.provider, "stored");
        assert_eq!(row.url, origin);
        assert!(row.cached_at.is_some(), "row marked cached");

        let cached = match service
            .resolve_item(&item_id, "poster")
            .await
            .expect("resolve again")
        {
            ImageResolution::Cached(c) => c,
            other => panic!("expected Cached on repeat, got {other:?}"),
        };
        assert_eq!(
            tokio::fs::read(&cached.path)
                .await
                .expect("read cached file again"),
            PNG_BYTES
        );
    }

    #[tokio::test]
    async fn stored_poster_without_row_redirects_when_caching_is_disabled() {
        // With the cache disabled the stored URL keeps the pure redirect
        // behaviour — no row is created, no origin request is made.
        let (_server, origin) = mock_png_origin(0).await;
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), false)
                .with_write_actor(db.handle.clone());

        let item_id = seed_item_with_stored_poster(&db.handle, "Example Title", &origin).await;

        match service
            .resolve_item(&item_id, "poster")
            .await
            .expect("resolve")
        {
            ImageResolution::Redirect(url) => assert_eq!(url, origin),
            other => panic!("expected Redirect when disabled, got {other:?}"),
        };
        assert!(
            mariner_db::models::media_image::find_best_item_kind(&db.pool, item_id, "poster")
                .await
                .expect("find row")
                .is_none(),
            "no row materialized while disabled"
        );
    }

    #[tokio::test]
    async fn disabled_service_redirects_to_row_url() {
        // `enabled = false`: rows hotlink to the origin; nothing is fetched
        // (the mock expects zero requests).
        let (_server, origin) = mock_png_origin(0).await;
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), false);

        let item_id = seed_item(&db).await;
        seed_item_image(&db.handle, &item_id, "poster", &origin).await;

        let resolution = service
            .resolve_item(&item_id, "poster")
            .await
            .expect("resolve");
        match resolution {
            ImageResolution::Redirect(url) => assert_eq!(url, origin),
            other => panic!("expected Redirect, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn stored_poster_without_rows_redirects_without_a_write_actor() {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true);

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        let t = now_secs();
        let poster_url = "https://example.test/posters/example_title.jpg";
        insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Example Title".to_owned())
                .poster_url(Some(poster_url.to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed metadata");

        // No image rows and no write actor (the service cannot materialize or
        // cache state without it): fall back to the metadata poster URL as a
        // redirect.
        let resolution = service
            .resolve_item(&item.id, "poster")
            .await
            .expect("resolve");
        match resolution {
            ImageResolution::Redirect(url) => assert_eq!(url, poster_url),
            other => panic!("expected Redirect, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn backdrop_without_row_chains_to_poster_route() {
        let (_server, origin) = mock_png_origin(0).await;
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true);

        let item_id = seed_item(&db).await;
        // A poster row exists, but no backdrop row anywhere (and no metadata
        // backdrop_url): the backdrop must chain to the poster route so the
        // hero wash always resolves instead of 404-ing.
        seed_item_image(&db.handle, &item_id, "poster", &origin).await;

        let resolution = service
            .resolve_item(&item_id, "backdrop")
            .await
            .expect("resolve");
        match resolution {
            ImageResolution::Redirect(url) => {
                assert_eq!(url, format!("/api/v1/items/{item_id}/images/poster"))
            }
            other => panic!("expected Redirect, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn backdrop_row_fills_cache_and_serves() {
        // Regression: the chain-to-poster check fired whenever the fallback
        // was None — which is ALSO true when a backdrop ROW exists — so every
        // item with a backdrop redirected to its poster and backdrops were
        // never served. A backdrop row must fall through to the cache.
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true)
                .with_write_actor(db.handle.clone());
        let (server, origin) = mock_png_origin(1).await;

        let item_id = seed_item(&db).await;
        seed_item_image(&db.handle, &item_id, "backdrop", &origin).await;

        let cached = match service
            .resolve_item(&item_id, "backdrop")
            .await
            .expect("resolve")
        {
            ImageResolution::Cached(c) => c,
            other => panic!("expected Cached backdrop bytes, got {other:?}"),
        };
        assert_eq!(cached.content_type, "image/png");
        assert_eq!(
            tokio::fs::read(&cached.path)
                .await
                .expect("read cached file"),
            PNG_BYTES
        );
        // Second resolution is a cache hit — the origin is not contacted again
        // (the mock expects exactly one request, verified on shutdown).
        let cached = match service
            .resolve_item(&item_id, "backdrop")
            .await
            .expect("resolve again")
        {
            ImageResolution::Cached(c) => c,
            other => panic!("expected Cached, got {other:?}"),
        };
        assert_eq!(
            tokio::fs::read(&cached.path)
                .await
                .expect("read cached file again"),
            PNG_BYTES
        );
        drop(server);
    }

    #[tokio::test]
    async fn show_backdrop_row_fills_cache_and_serves() {
        // Same regression as [`backdrop_row_fills_cache_and_serves`], on the
        // show resolver — the chain check was duplicated across all three.
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true)
                .with_write_actor(db.handle.clone());
        let (server, origin) = mock_png_origin(1).await;

        let lib = seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
        let show = seed_tv_show(&db.handle, &lib.id, "Example Title TV", None).await;
        let now = now_secs();
        db.handle
            .upsert(
                WritePriority::Low,
                TableName::TvShowImages,
                vec![
                    "id",
                    "show_id",
                    "kind",
                    "provider",
                    "url",
                    "created_at",
                    "updated_at",
                ],
                vec![
                    SqlValue::text(ImageId::new().to_string()),
                    SqlValue::text(show.id.to_string()),
                    SqlValue::text("backdrop"),
                    SqlValue::text("tmdb"),
                    SqlValue::text(&origin),
                    SqlValue::integer(now),
                    SqlValue::integer(now),
                ],
                vec!["show_id", "kind", "url"],
                vec!["updated_at"],
            )
            .await
            .expect("upsert tv_show_images row");

        let cached = match service
            .resolve_show(&show.id, "backdrop")
            .await
            .expect("resolve")
        {
            ImageResolution::Cached(c) => c,
            other => panic!("expected Cached backdrop bytes, got {other:?}"),
        };
        assert_eq!(cached.content_type, "image/png");
        assert_eq!(
            tokio::fs::read(&cached.path)
                .await
                .expect("read cached file"),
            PNG_BYTES
        );
        drop(server);
    }

    #[tokio::test]
    async fn poster_missing_falls_back_to_still_row() {
        let (_server, origin) = mock_png_origin(1).await;
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true)
                .with_write_actor(db.handle.clone());

        let item_id = seed_item(&db).await;
        // Episodes keep their landscape still as a "still" row; a missing
        // "poster" row falls back to it and serves its bytes.
        seed_item_image(&db.handle, &item_id, "still", &origin).await;

        let cached = match service
            .resolve_item(&item_id, "poster")
            .await
            .expect("resolve")
        {
            ImageResolution::Cached(c) => c,
            other => panic!("expected Cached, got {other:?}"),
        };
        assert_eq!(cached.content_type, "image/png");
        // The still row is served through the poster cache slot — per-row
        // path under {cache_dir}/{item_id}/poster/.
        assert!(
            cached
                .path
                .starts_with(cache_dir.path().join(item_id.to_string()).join("poster"))
        );
        assert_eq!(
            tokio::fs::read(&cached.path)
                .await
                .expect("read cached file"),
            PNG_BYTES
        );
    }

    #[tokio::test]
    async fn oversized_origin_is_not_cached() {
        let server = MockServer::start().await;
        let oversized = vec![0u8; (MAX_IMAGE_BYTES + 1) as usize];
        Mock::given(method("GET"))
            .and(path(ORIGIN_PATH))
            .respond_with(ResponseTemplate::new(200).set_body_raw(oversized, "image/png"))
            .expect(1)
            .mount(&server)
            .await;
        let origin = format!("{}{}", server.uri(), ORIGIN_PATH);

        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true)
                .with_write_actor(db.handle.clone());

        let item_id = seed_item(&db).await;
        seed_item_image(&db.handle, &item_id, "poster", &origin).await;

        let resolution = service
            .resolve_item(&item_id, "poster")
            .await
            .expect("resolve");
        assert!(
            matches!(resolution, ImageResolution::NotFound),
            "an over-cap origin body must not be cached or served: {resolution:?}"
        );
    }

    /// The streaming cap must be exercised without a Content-Length header:
    /// `set_body_raw` lets the header check return NotFound first, so a
    /// chunked origin is the only fixture that proves the body loop's bound.
    #[tokio::test]
    async fn oversized_chunked_origin_without_content_length_is_not_cached() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let origin = format!("http://{addr}{ORIGIN_PATH}");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut request = [0u8; 1024];
            let _ = socket.read(&mut request).await;
            let body = vec![b'x'; (MAX_IMAGE_BYTES + 1) as usize];
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                )
                .await
                .expect("headers");
            // One chunk larger than the cap, then the terminator. No
            // Content-Length header exists, so the pre-read check cannot
            // reject it; the streaming loop must.
            socket
                .write_all(format!("{:x}\r\n", body.len()).as_bytes())
                .await
                .expect("chunk size");
            let _ = socket.write_all(&body).await;
            let _ = socket.write_all(b"\r\n0\r\n\r\n").await;
        });

        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true)
                .with_write_actor(db.handle.clone());
        let item_id = seed_item(&db).await;
        seed_item_image(&db.handle, &item_id, "poster", &origin).await;

        let resolution = service
            .resolve_item(&item_id, "poster")
            .await
            .expect("resolve");
        assert!(
            matches!(resolution, ImageResolution::NotFound),
            "an over-cap chunked origin body must not be cached or served: {resolution:?}"
        );
        let _ = server.await;
    }

    #[tokio::test]
    async fn origin_failure_redirects_to_row_url() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(ORIGIN_PATH))
            .respond_with(ResponseTemplate::new(500))
            .expect(1)
            .mount(&server)
            .await;
        let origin = format!("{}{}", server.uri(), ORIGIN_PATH);

        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true)
                .with_write_actor(db.handle.clone());

        let item_id = seed_item(&db).await;
        seed_item_image(&db.handle, &item_id, "poster", &origin).await;

        // A non-success origin response is never cached — the client redirects
        // to the origin URL and fails there the same way it would have on a
        // hotlinked <img>.
        let resolution = service
            .resolve_item(&item_id, "poster")
            .await
            .expect("resolve");
        match resolution {
            ImageResolution::Redirect(url) => assert_eq!(url, origin),
            other => panic!("expected Redirect, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn poster_override_redirects_to_promoted_url() {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true);

        let item_id = seed_item(&db).await;
        let row_url = "https://example.test/posters/example_title-row.jpg";
        seed_item_image(&db.handle, &item_id, "poster", row_url).await;
        // A promoted poster (metadata override) must win over the cached
        // provider row even though the row itself still exists.
        let pick_url = "https://example.test/posters/example_title-pick.jpg";
        seed_metadata_override(&db.handle, &item_id, "poster_url", pick_url).await;

        let resolution = service
            .resolve_item(&item_id, "poster")
            .await
            .expect("resolve");
        match resolution {
            ImageResolution::Redirect(url) => assert_eq!(url, pick_url),
            other => panic!("expected Redirect to the promoted url, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn backdrop_override_redirects_to_promoted_url_when_not_best() {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true);

        let item_id = seed_item(&db).await;
        // Two backdrop rows; the user promotes the lower-scored one, which is
        // NOT the best-of-kind row the proxy would otherwise serve — the pick
        // must win, not the provider default (the backdrop-override bug).
        let pick_url = "https://example.test/backdrops/example_title-pick.jpg";
        seed_item_image_scored(&db.handle, &item_id, "backdrop", pick_url, 5.0).await;
        seed_item_image_scored(
            &db.handle,
            &item_id,
            "backdrop",
            "https://example.test/backdrops/example_title-best.jpg",
            9.0,
        )
        .await;
        seed_metadata_override(&db.handle, &item_id, "backdrop_url", pick_url).await;

        let resolution = service
            .resolve_item(&item_id, "backdrop")
            .await
            .expect("resolve");
        match resolution {
            ImageResolution::Redirect(url) => assert_eq!(url, pick_url),
            other => panic!("expected Redirect to the promoted url, got {other:?}"),
        }
    }

    // -- people headshots ------------------------------

    #[tokio::test]
    async fn person_headshot_caches_and_serves_without_refetching() {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true)
                .with_write_actor(db.handle.clone());
        let (_server, origin) = mock_png_origin(1).await;

        let person = seed_person_with_headshot(&db.handle, "Test Person", &origin).await;
        seed_person_image(&db.handle, &person.id, &origin).await;

        // Miss → fetch, cache, serve.
        let cached = match service.resolve_person(&person.id).await.expect("resolve") {
            ImageResolution::Cached(c) => c,
            other => panic!("expected Cached, got {other:?}"),
        };
        assert_eq!(cached.content_type, "image/png");
        assert!(
            cached.path.starts_with(
                cache_dir
                    .path()
                    .join(person.id.to_string())
                    .join("headshot")
            )
        );
        assert_eq!(
            tokio::fs::read(&cached.path)
                .await
                .expect("read cached file"),
            PNG_BYTES
        );

        // Second resolution is a cache hit — the origin is not contacted again
        // (the mock expects exactly one request, verified on shutdown).
        let cached = match service
            .resolve_person(&person.id)
            .await
            .expect("resolve again")
        {
            ImageResolution::Cached(c) => c,
            other => panic!("expected Cached, got {other:?}"),
        };
        assert_eq!(
            tokio::fs::read(&cached.path)
                .await
                .expect("read cached file again"),
            PNG_BYTES
        );
    }

    #[tokio::test]
    async fn person_without_row_redirects_to_stored_headshot_url() {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true);

        // Person with only a stored `headshot_url` (no `people_images` row)
        // and no write actor: the route must 302 to the stored origin URL.
        let origin = "https://img.example/keanu.jpg";
        let person = seed_person_with_headshot(&db.handle, "Test Person", origin).await;

        let resolution = service.resolve_person(&person.id).await.expect("resolve");
        match resolution {
            ImageResolution::Redirect(url) => assert_eq!(url, origin),
            other => panic!("expected Redirect, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn person_without_headshot_is_not_found() {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true);

        // A person with no headshot anywhere: no row, no column URL — NotFound.
        let person = seed_person(&db.handle, "No Photo").await;

        let err = service
            .resolve_person(&person.id)
            .await
            .expect_err("no headshot");
        assert!(
            matches!(err, ImageServiceError::NotFound { .. }),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn person_with_empty_image_url_is_not_found() {
        // Issue 11 regression: a headshot row seeded with an empty url (TVDb
        // people without photos) must never origin-fetch "" — NotFound, no
        // fetch attempted (the mock expects zero requests).
        let (_server, _origin) = mock_png_origin(0).await;
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true)
                .with_write_actor(db.handle.clone());

        let person = seed_person(&db.handle, "Empty Url").await;
        seed_person_image(&db.handle, &person.id, "").await;

        let err = service
            .resolve_person(&person.id)
            .await
            .expect_err("empty url must not fetch");
        assert!(
            matches!(err, ImageServiceError::NotFound { .. }),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn person_with_empty_headshot_url_fallback_is_not_found() {
        // Issue 11 regression: the no-row fallback must not redirect to an
        // empty stored headshot URL — NotFound instead of a redirect to "".
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let service =
            ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true);

        let person = seed_person_with_headshot(&db.handle, "Empty Fallback", "").await;

        let err = service
            .resolve_person(&person.id)
            .await
            .expect_err("empty fallback url must not redirect");
        assert!(
            matches!(err, ImageServiceError::NotFound { .. }),
            "expected NotFound, got {err:?}"
        );
    }
}
