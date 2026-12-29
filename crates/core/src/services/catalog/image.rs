//! Local artwork cache — the fetch-through proxy behind the image routes and
//! the enrichment prefetch hook. DB rows hold origin URLs; the cache is derived.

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

mod thumbnail;
pub use thumbnail::{ThumbnailBusy, ThumbnailSlot};

/// Hard cap on an origin body: 10 MiB is far above any legitimate poster or
/// backdrop and stops an origin (or a redirect) streaming unbounded bytes.
const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ImageServiceError {
    #[error("no artwork of kind '{kind}' for {subject_type} '{subject_id}'")]
    NotFound {
        subject_type: &'static str,
        subject_id: String,
        kind: String,
    },
    #[error("failed to fetch origin artwork '{url}': {detail}")]
    FetchFailed { url: String, detail: String },
    #[error("origin returned non-image content type for '{url}': {content_type}")]
    NotAnImage { url: String, content_type: String },
    #[error("image service HTTP client failed to build: {0}")]
    Client(String),
    #[error("repository error: {0}")]
    Repository(#[from] mariner_db::models::error::ModelError),
    #[error("write-actor error: {0}")]
    Write(String),
}

#[derive(Debug)]
pub struct CachedImage {
    pub path: PathBuf,
    pub content_type: String,
}

#[derive(Debug)]
pub enum ImageResolution {
    Cached(CachedImage),
    /// No cached bytes: redirect here instead. Covers caching disabled, an
    /// offline origin, or a URL that could not be materialized on this serve.
    Redirect(String),
    NotFound,
}

#[derive(Clone)]
pub struct ImageService {
    pool: SqlitePool,
    cache_dir: PathBuf,
    enabled: bool,
    /// Apply the outbound SSRF guard (production only; tests target loopback).
    ssrf_guard: bool,
    client: HttpClient,
    semaphore: Arc<Semaphore>,
    thumbnails: Arc<thumbnail::Thumbnails>,
    write_actor: Option<WriteActorHandle>,
}

impl ImageService {
    /// Fails only when the shared HTTP client cannot be built (TLS backend).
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
            thumbnails: Arc::default(),
            write_actor: None,
        })
    }

    /// The pool — exposed for the library-grant gate in the API layer.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Test constructor: no-proxy client and explicit cache dir/`enabled`, so
    /// tests cover both the cached and hotlink paths.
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
            thumbnails: Arc::default(),
            write_actor: None,
        }
    }

    /// A missing `poster` falls back to the `still` kind (episodes keep their
    /// still in `poster_url`); a missing backdrop chains to the poster route.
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
        // Overrides win over cached provider art, so a promoted variant
        // redirects to its origin URL. Only the no-row path reads metadata.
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
        // No row: fall back to the stored (override-aware) URL columns.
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
        // No row and no stored URL: chain to the poster route so a backdrop
        // always resolves. A backdrop row must fall through to the cache.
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
        // No row and no stored URL: chain to the poster route so a backdrop
        // always resolves. A backdrop row falls through to the cache.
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
        // No row and no stored URL: chain to the poster route so a backdrop
        // always resolves. A backdrop row falls through to the cache.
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

    /// The headshot row is authoritative; with no row, the stored
    /// `headshot_url` is materialized into one on first serve.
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

    /// No kind fallback chain and no origin redirect on miss: the variant
    /// either caches or 404s.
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

    /// The select route loads this to learn the kind and URL before writing
    /// the override.
    pub async fn variant(
        &self,
        item_id: &ItemId,
        image_id: &crate::ImageId,
    ) -> Result<Option<MediaImage>, ImageServiceError> {
        Ok(media_image::find_by_id_and_item(&self.pool, image_id.clone(), item_id.clone()).await?)
    }

    /// All variants, each flagged as the current effective art: a promoted
    /// override wins over the provider's best-of-kind row, else best-of-kind
    /// is selected.
    pub async fn variants(
        &self,
        item_id: &ItemId,
    ) -> Result<Vec<(MediaImage, bool)>, ImageServiceError> {
        let rows = media_image::find_by_item_id(&self.pool, item_id.clone()).await?;
        // Same overrides-only read as `resolve_item`: no metadata query.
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

    /// Resolve one kind to cached bytes (filling on miss) or a redirect.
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
            // No artwork row: the artwork exists only in the stored URL
            // columns. With the cache and a write actor, materialize a row
            // and fill it — otherwise every view hits the origin and the
            // image never becomes local.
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
            // The fresh row is uncached: fill it, degrading to the hotlink if
            // this server cannot reach the origin.
            let path = self
                .cache_dir
                .join(subject_id)
                .join(kind)
                .join(image_id.to_string());
            return self
                .fetch_from_origin(path, table, &image_id, url, None, true)
                .await;
        };

        // An empty/whitespace URL means no image (TVDb people without photos
        // seed `url = ""`): never fetch or redirect to it.
        if image.url.trim().is_empty() {
            return Err(ImageServiceError::NotFound {
                subject_type,
                subject_id: subject_id.to_owned(),
                kind: kind.to_owned(),
            });
        }

        // Per-row path `{cache_dir}/{subject_id}/{kind}/{image_id}`: the row
        // id keeps same-kind variants from sharing a file, while the
        // per-subject directory stays the CacheCleaner unit.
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

        // Fetch under the semaphore and re-check the file: a concurrent
        // request may have filled it while we waited (bounded double-fetch).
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

    /// Fetch under the semaphore, re-check the file, download, write via
    /// tmp+rename, then mark the row cached. `degrade_to_redirect` turns an
    /// unreachable origin into a hotlink redirect (the browser may still reach
    /// it).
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
            // A concurrent request may have filled the cache while we waited,
            // and its content-type write may not have landed: re-read the row.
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
                // Refuse rather than 302 the client at a private URL, which
                // would be browser-side SSRF.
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

        // tmp + rename so a concurrent reader never sees a half-written
        // image, then mark the row cached.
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

    /// After a concurrent fill the pre-semaphore snapshot may predate the
    /// filler's write (narrow race: correct bytes, possibly stale label).
    async fn fresh_content_type(
        &self,
        table: TableName,
        image_id: &crate::ImageId,
    ) -> Result<Option<String>, ImageServiceError> {
        Ok(media_image::find_content_type(&self.pool, table, image_id.clone()).await?)
    }
}

/// The stored column to use per kind: `poster`/`still` → `poster_url`
/// (episodes keep their still there), `backdrop` → `backdrop_url`.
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

    /// Origin bytes, distinguishable from anything the service could serve.
    const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\nmariner-artwork-test";
    /// The image row's `url` is `server.uri + ORIGIN_PATH`.
    const ORIGIN_PATH: &str = "/artwork/poster.png";

    /// A wiremock origin serving [`PNG_BYTES`] as `image/png`, expecting
    /// exactly `calls` requests (verified on shutdown).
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

        let cached = match service
            .resolve_item(&item_id, "poster")
            .await
            .expect("resolve")
        {
            ImageResolution::Cached(c) => c,
            other => panic!("expected Cached, got {other:?}"),
        };
        assert_eq!(cached.content_type, "image/png");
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
        // Artwork only in the metadata `poster_url` column (no image row): the
        // first serve must materialize a row and fill the cache.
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

        // No write actor, so no row can be materialized: redirect to the
        // metadata poster URL.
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
        // A poster row exists but no backdrop row or metadata backdrop_url.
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
        // Regression: the chain check fired whenever `fallback` was None —
        // also true for a backdrop row — so backdrops were never served.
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
        // Same regression as above, on the show resolver.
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
        // The still is served through the poster cache slot.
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

    /// Needs a chunked origin: `set_body_raw` sets Content-Length, which the
    /// header check rejects first, leaving the streaming bound unproven.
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
            // One chunk over the cap, no Content-Length: only the streaming
            // loop can reject it.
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
        // Two backdrop rows; the user promotes the lower-scored one, which
        // must win over the provider's best-of-kind row.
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

        // Only a stored `headshot_url` and no write actor: redirect to it.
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
        // An empty `url` (TVDb people without photos) must be NotFound, never
        // an origin fetch of "".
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
        // An empty stored fallback must be NotFound, never a redirect to "".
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
