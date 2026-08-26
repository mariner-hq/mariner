//! Local artwork serving routes (ADR-068) — the fetch-through proxy backed by
//! [`ImageService`].
//!
//! Each route resolves one artwork kind for an owner (item / show / season):
//! cache hit → serve the bytes; miss → fetch the origin, cache, serve; no
//! artwork → 302 to the stored origin URL (legacy items keep working); nothing
//! anywhere → 404. Auth is the same session-cookie gate as every other route —
//! same-origin `<img>` tags send the cookie automatically.

use axum::extract::{Path, State};
use axum::http::header;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use mariner_core::domain::{ItemId, SeasonId, ShowId};
use mariner_core::services::{CachedImage, ImageResolution, ImageService};

use crate::error::{ApiError, ErrorBody};
use crate::middleware::AuthUser;
use crate::AppState;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody as _;

/// Routes for `/api/v1/items/{id}/images/{kind}`, `/api/v1/shows/{id}/images/{kind}`
/// and `/api/v1/seasons/{id}/images/{kind}`.
pub fn router() -> Router<AppState> {
    // Path params use `:param` (matchit 0.7 / axum 0.7 syntax) — `{param}`
    // would be treated as a literal segment and never match.
    Router::new()
        .route("/api/v1/items/:id/images/:kind", get(get_item_image))
        .route("/api/v1/shows/:id/images/:kind", get(get_show_image))
        .route("/api/v1/seasons/:id/images/:kind", get(get_season_image))
}

/// The artwork kinds the image routes serve. `kind` is also a path segment in
/// the cache layout (`{cache_dir}/{owner_id}/{kind}`), so it is allowlisted
/// here rather than passed through — defense-in-depth against a crafted kind
/// smuggling path separators (the DB row lookup already blocks it, but a 400
/// is cheaper and clearer than a 404).
const IMAGE_KINDS: [&str; 3] = ["poster", "backdrop", "still"];

fn checked_kind(kind: &str) -> Result<(), ApiError> {
    if IMAGE_KINDS.contains(&kind) {
        Ok(())
    } else {
        Err(ApiError::BadRequest(format!(
            "unknown artwork kind '{kind}' — expected one of: poster, backdrop, still"
        )))
    }
}

/// Serve a media item's artwork (poster / backdrop / still).
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/images/{kind}",
    tag = "items",
    params(
        ("id" = String, Path, description = "Media item id"),
        ("kind" = String, Path, description = "Artwork kind: poster | backdrop | still"),
    ),
    responses(
        (status = 200, description = "Image bytes (cached or freshly fetched)"),
        (status = 302, description = "Redirect to the origin URL (no cached copy yet)"),
        (status = 404, description = "No artwork of this kind", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    )
)]
async fn get_item_image(
    State(service): State<Option<ImageService>>,
    _auth: AuthUser,
    Path((id, kind)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let service =
        service.ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    checked_kind(&kind)?;
    let item_id = ItemId::parse_str(&id)?;
    match service.resolve_item(&item_id, &kind).await {
        Ok(resolution) => respond(resolution, &id, &kind).await,
        Err(e) => Err(api_error(e, &id, &kind)),
    }
}

/// Serve a show's artwork (poster / backdrop).
#[utoipa::path(
    get,
    path = "/api/v1/shows/{id}/images/{kind}",
    tag = "shows",
    params(
        ("id" = String, Path, description = "Show id"),
        ("kind" = String, Path, description = "Artwork kind: poster | backdrop"),
    ),
    responses(
        (status = 200, description = "Image bytes (cached or freshly fetched)"),
        (status = 302, description = "Redirect to the origin URL (no cached copy yet)"),
        (status = 404, description = "No artwork of this kind", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    )
)]
async fn get_show_image(
    State(service): State<Option<ImageService>>,
    _auth: AuthUser,
    Path((id, kind)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let service =
        service.ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    checked_kind(&kind)?;
    let show_id = ShowId::parse_str(&id)?;
    match service.resolve_show(&show_id, &kind).await {
        Ok(resolution) => respond(resolution, &id, &kind).await,
        Err(e) => Err(api_error(e, &id, &kind)),
    }
}

/// Serve a season's artwork (poster / backdrop).
#[utoipa::path(
    get,
    path = "/api/v1/seasons/{id}/images/{kind}",
    tag = "shows",
    params(
        ("id" = String, Path, description = "Season id"),
        ("kind" = String, Path, description = "Artwork kind: poster | backdrop"),
    ),
    responses(
        (status = 200, description = "Image bytes (cached or freshly fetched)"),
        (status = 302, description = "Redirect to the origin URL (no cached copy yet)"),
        (status = 404, description = "No artwork of this kind", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    )
)]
async fn get_season_image(
    State(service): State<Option<ImageService>>,
    _auth: AuthUser,
    Path((id, kind)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let service =
        service.ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    checked_kind(&kind)?;
    let season_id = SeasonId::parse_str(&id)?;
    match service.resolve_season(&season_id, &kind).await {
        Ok(resolution) => respond(resolution, &id, &kind).await,
        Err(e) => Err(api_error(e, &id, &kind)),
    }
}

/// Turn a resolution into a response: serve cached bytes, or 302 to the
/// origin URL when there is no cached copy.
async fn respond(
    resolution: ImageResolution,
    owner_id: &str,
    kind: &str,
) -> Result<Response, ApiError> {
    match resolution {
        ImageResolution::Cached(CachedImage { path, content_type }) => {
            let bytes = tokio::fs::read(&path).await.map_err(|e| {
                ApiError::Internal(format!(
                    "cached image {path:?} unreadable: {e} (re-fetch on next request)"
                ))
            })?;
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, content_type)
                .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                .body(axum::body::Body::from(bytes))
                .map_err(|e| ApiError::Internal(format!("image response failed to build: {e}")))
        }
        ImageResolution::Redirect(url) => Response::builder()
            .status(StatusCode::FOUND)
            .header(header::LOCATION, url)
            .body(axum::body::Body::empty())
            .map_err(|e| ApiError::Internal(format!("redirect response failed to build: {e}"))),
        ImageResolution::NotFound => Err(ApiError::NotFound(format!(
            "no {kind} artwork for {owner_id}"
        ))),
    }
}

fn api_error(e: mariner_core::services::ImageServiceError, owner_id: &str, kind: &str) -> ApiError {
    match e {
        mariner_core::services::ImageServiceError::NotFound { .. } => {
            ApiError::NotFound(format!("no {kind} artwork for {owner_id}"))
        }
        mariner_core::services::ImageServiceError::NotAnImage { url, content_type } => {
            ApiError::BadGateway(format!(
                "origin {url} returned {content_type}, not an image"
            ))
        }
        other => ApiError::Internal(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::domain::ImageId;
    use mariner_core::models::library::LibraryType;
    use mariner_core::models::media_metadata::NewMediaMetadata;
    use mariner_core::test_support::{
        insert_media_metadata, now_secs, seed_library, seed_media_item, seed_media_metadata,
        test_db, TestDb,
    };
    use mariner_core::write_actor::{SqlValue, TableName, WritePriority};
    use tower::util::ServiceExt;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// Bytes the wiremock origin serves as `image/png`.
    const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\nmariner-artwork-route-test";

    /// Build an authenticated `AppState` with the image service wired in. The
    /// write actor is attached so cache fills also mark their rows.
    async fn state_with_images() -> (AppState, String, TestDb, tempfile::TempDir) {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let state = AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_images(
                ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true)
                    .with_write_actor(db.handle.clone()),
            );
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(admin.id)
            .await
            .expect("create session");
        (state, token, db, cache_dir)
    }

    /// Insert a `media_item_images` row through the write actor (ADR-014) —
    /// the generic upsert, idempotent on `ON CONFLICT(media_item_id, kind, url)`.
    async fn seed_item_image(db: &TestDb, item_id: &ItemId, kind: &str, url: &str) {
        let now = now_secs();
        db.handle
            .upsert(
                WritePriority::Low,
                TableName::MediaItemImages,
                vec![
                    "id",
                    "media_item_id",
                    "kind",
                    "provider",
                    "url",
                    "created_at",
                    "updated_at",
                ],
                vec![
                    SqlValue::text(ImageId::new().to_string()),
                    SqlValue::text(item_id.to_string()),
                    SqlValue::text(kind),
                    SqlValue::text("tmdb"),
                    SqlValue::text(url),
                    SqlValue::integer(now),
                    SqlValue::integer(now),
                ],
                vec!["media_item_id", "kind", "url"],
                vec!["updated_at"],
            )
            .await
            .expect("upsert media_item_images row");
    }

    /// GET `uri` with the session cookie; `None` token = no cookie at all.
    ///
    /// Takes `&Router<()>`: `Router::with_state` is generic, so the tests
    /// build `router().with_state(state)` with the state type inferred to `()`
    /// — the only `Router` type that implements `Service` (and thus
    /// `tower::ServiceExt::oneshot`), same as every other route test.
    async fn get(app: &Router, uri: &str, token: Option<&str>) -> Response {
        let mut builder = Request::builder().uri(uri);
        if let Some(token) = token {
            builder = builder.header("cookie", format!("mariner_session={token}"));
        }
        app.clone()
            .oneshot(builder.body(Body::empty()).expect("request body"))
            .await
            .expect("response")
    }

    /// Collect a response body as raw bytes.
    async fn body_bytes(res: Response) -> Vec<u8> {
        use http_body_util::BodyExt;
        res.into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes()
            .to_vec()
    }

    #[tokio::test]
    async fn get_serves_cached_bytes_after_first_request_fills_cache() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/poster.png"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(PNG_BYTES.to_vec(), "image/png"))
            .expect(1) // the origin is hit once: the first request fills the cache
            .mount(&server)
            .await;
        let origin = format!("{}{}", server.uri(), "/poster.png");

        let (state, token, db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        seed_media_metadata(&db.handle, &item.id, "Example Title").await;
        seed_item_image(&db, &item.id, "poster", &origin).await;

        let uri = format!("/api/v1/items/{}/images/poster", item.id);

        // Miss → fetch, cache, serve.
        let res = get(&app, &uri, Some(&token)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::CONTENT_TYPE)
                .expect("content-type"),
            "image/png"
        );
        assert_eq!(body_bytes(res).await, PNG_BYTES);

        // Hit → serve the cached bytes without touching the origin again.
        let res = get(&app, &uri, Some(&token)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_bytes(res).await, PNG_BYTES);
    }

    #[tokio::test]
    async fn get_on_legacy_item_redirects_to_stored_poster_url() {
        let (state, token, db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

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

        // No image rows: the route 302s to the metadata's poster URL.
        let res = get(
            &app,
            &format!("/api/v1/items/{}/images/poster", item.id),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FOUND);
        assert_eq!(
            res.headers().get(header::LOCATION).expect("location"),
            poster_url
        );
    }

    #[tokio::test]
    async fn get_with_unknown_kind_returns_400() {
        let (state, token, _db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let res = get(
            &app,
            &format!("/api/v1/items/{}/images/fanart", ItemId::new()),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn get_without_session_returns_401() {
        let (state, _token, _db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let res = get(
            &app,
            &format!("/api/v1/items/{}/images/poster", ItemId::new()),
            None,
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn get_on_missing_item_returns_404() {
        let (state, token, _db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        // No item, no image rows, no metadata fallback: nothing to redirect
        // to — 404.
        let missing = ItemId::new();
        let res = get(
            &app,
            &format!("/api/v1/items/{missing}/images/poster"),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = crate::test_helpers::body_json(res).await;
        assert_eq!(body["code"], "not_found");
    }
}
