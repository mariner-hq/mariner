//! Local artwork serving routes — the fetch-through proxy backed by
//! [`ImageService`]. A hit serves the bytes, a miss fetches and caches, and no
//! artwork anywhere is a 404.

use axum::extract::{Path, Query, State, rejection::QueryRejection};
use axum::http::StatusCode;
use axum::http::header;
use axum::response::Response;
use axum::routing::{get, put};
use axum::{Json, Router};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{CachedImage, ImageResolution, ImageService, OverrideService};
use mariner_core::{ImageId, ItemId, PersonId, SeasonId, ShowId};

use crate::AppState;
use crate::error::{ApiError, ErrorBody};
use crate::middleware::AuthUser;
use crate::routes::dto::{ArtworkBytes, ArtworkSize, ImageVariantResponse};

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody as _;

/// Gate an artwork read on BOTH library grant and parental ceiling — the same
/// pair every other single-item surface applies, so an ungranted or
/// over-ceiling caller gets the same 404 as a missing item.
async fn assert_item_art(
    service: &ImageService,
    auth: &AuthUser,
    item_id: ItemId,
) -> Result<(), ApiError> {
    mariner_core::services::access::assert_item_grant(
        service.pool(),
        item_id.clone(),
        auth.is_admin(),
        &auth.id(),
    )
    .await?;
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    mariner_core::services::parental::assert_item_viewable(
        service.pool(),
        restriction.as_ref(),
        item_id,
    )
    .await?;
    Ok(())
}

/// [`assert_item_art`] for a show id.
async fn assert_show_art(
    service: &ImageService,
    auth: &AuthUser,
    show_id: ShowId,
) -> Result<(), ApiError> {
    mariner_core::services::access::assert_show_grant(
        service.pool(),
        show_id.clone(),
        auth.is_admin(),
        &auth.id(),
    )
    .await?;
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    mariner_core::services::parental::assert_show_viewable(
        service.pool(),
        restriction.as_ref(),
        show_id,
    )
    .await?;
    Ok(())
}

/// Routes for the local artwork cache: the fetch-through kind routes plus the
/// Phase-5 art picker (list variants / serve a variant / promote a variant to
/// effective art).
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/items/:id/images", get(list_item_images))
        .route("/api/v1/items/:id/images/:kind", get(get_item_image))
        .route(
            "/api/v1/items/:id/images/variant/:image_id",
            get(get_item_image_variant),
        )
        .route(
            "/api/v1/items/:id/images/:image_id/select",
            put(select_item_image),
        )
        .route("/api/v1/shows/:id/images/:kind", get(get_show_image))
        .route("/api/v1/seasons/:id/images/:kind", get(get_season_image))
        .route("/api/v1/people/:id/images/:kind", get(get_person_image))
}

/// The artwork kinds the image routes serve. `kind` is also a path segment in
/// the cache layout (`{cache_dir}/{subject_id}/{kind}`), so it is allowlisted
/// here rather than passed through — defense-in-depth against a crafted kind
/// smuggling path separators (the DB row lookup already blocks it, but a 400
/// is cheaper and clearer than a 404).
const IMAGE_KINDS: [&str; 3] = ["poster", "backdrop", "still"];

/// The artwork kinds the people image route serves. People carry a single
/// headshot today; a fixed allowlist keeps the kind path segment from
/// smuggling path separators (same defense-in-depth as [`IMAGE_KINDS`]).
const PERSON_IMAGE_KINDS: [&str; 1] = ["headshot"];

pub(crate) fn checked_kind(kind: &str) -> Result<(), ApiError> {
    if IMAGE_KINDS.contains(&kind) {
        Ok(())
    } else {
        Err(ApiError::BadRequest(format!(
            "unknown artwork kind '{kind}' — expected one of: poster, backdrop, still"
        )))
    }
}

fn checked_person_kind(kind: &str) -> Result<(), ApiError> {
    if PERSON_IMAGE_KINDS.contains(&kind) {
        Ok(())
    } else {
        Err(ApiError::BadRequest(format!(
            "unknown person artwork kind '{kind}' — expected: headshot"
        )))
    }
}

#[derive(serde::Deserialize)]
struct ArtworkQuery {
    size: Option<ArtworkSize>,
}

type SizeQuery = Result<Query<ArtworkQuery>, QueryRejection>;

fn requested_size(query: SizeQuery) -> Result<Option<ArtworkSize>, ApiError> {
    query
        .map(|Query(q)| q.size)
        .map_err(|_| ApiError::BadRequest("expected size=thumb or no size".into()))
}

async fn respond_kind(
    service: &ImageService,
    resolve: impl Future<Output = Result<ImageResolution, mariner_core::services::ImageServiceError>>,
    id: &str,
    kind: &str,
    size: Option<ArtworkSize>,
) -> Result<Response, ApiError> {
    let Some(ArtworkSize::Thumb) = size else {
        return respond(resolve.await.map_err(|e| api_error(e, id, kind))?, id, kind).await;
    };
    let _slot = service
        .thumbnail_slot(id, kind)
        .await
        .map_err(|_| ApiError::ServiceUnavailable("thumbnail queue full".into()))?;
    // Keep provider URLs and filesystem details out of thumbnail failures.
    let source = match resolve.await {
        Ok(source) => source,
        Err(mariner_core::services::ImageServiceError::NotFound { .. }) => {
            ImageResolution::NotFound
        }
        Err(
            mariner_core::services::ImageServiceError::FetchFailed { .. }
            | mariner_core::services::ImageServiceError::NotAnImage { .. },
        ) => ImageResolution::NotFound,
        Err(_) => return Err(ApiError::Internal("artwork lookup failed".into())),
    };
    let jpeg = service
        .thumbnail(source, kind)
        .await
        .map_err(|_| ApiError::ServiceUnavailable("thumbnail workers busy".into()))?
        .ok_or_else(|| ApiError::NotFound("thumbnail unavailable".into()))?;
    Response::builder()
        .header(header::CONTENT_TYPE, "image/jpeg")
        .header(header::CACHE_CONTROL, "private, no-cache")
        .body(axum::body::Body::from(jpeg))
        .map_err(|_| ApiError::Internal("thumbnail response failed".into()))
}

/// Serve a media item's artwork (poster / backdrop / still).
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/images/{kind}",
    tag = "items",
    params(
        ("id" = String, Path, description = "Media item id"),
        ("kind" = String, Path, description = "Artwork kind: poster | backdrop | still"),
        ("size" = Option<ArtworkSize>, Query, description = "thumb: JPEG from JPEG/PNG, fit within 320x480 (poster) or 640x360 (still/backdrop), no upscale or redirect. Omit for original."),
    ),
    responses(
        (status = 400, description = "Invalid size or kind", body = ErrorBody),
        (status = 503, description = "Cache unavailable or thumbnail queue full", body = ErrorBody),
        (status = 200, description = "JPEG thumbnail or original image", content(
            (ArtworkBytes = "image/jpeg"), (ArtworkBytes = "image/*")
        )),
        (status = 302, description = "Redirect to the origin URL (no cached copy yet)"),
        (status = 404, description = "No artwork of this kind", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    )
)]
async fn get_item_image(
    State(service): State<Option<ImageService>>,
    auth: AuthUser,
    query: SizeQuery,
    Path((id, kind)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let size = requested_size(query)?;
    let service =
        service.ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    checked_kind(&kind)?;
    let item_id = ItemId::parse_str(&id)?;
    assert_item_art(&service, &auth, item_id.clone()).await?;
    respond_kind(
        &service,
        service.resolve_item(&item_id, &kind),
        &id,
        &kind,
        size,
    )
    .await
}

/// Serve a show's artwork (poster / backdrop).
#[utoipa::path(
    get,
    path = "/api/v1/shows/{id}/images/{kind}",
    tag = "shows",
    params(
        ("id" = String, Path, description = "Show id"),
        ("kind" = String, Path, description = "Artwork kind: poster | backdrop"),
        ("size" = Option<ArtworkSize>, Query, description = "thumb: JPEG from JPEG/PNG, fit within 320x480 (poster) or 640x360 (backdrop), no upscale or redirect. Omit for original."),
    ),
    responses(
        (status = 400, description = "Invalid size or kind", body = ErrorBody),
        (status = 503, description = "Cache unavailable or thumbnail queue full", body = ErrorBody),
        (status = 200, description = "JPEG thumbnail or original image", content(
            (ArtworkBytes = "image/jpeg"), (ArtworkBytes = "image/*")
        )),
        (status = 302, description = "Redirect to the origin URL (no cached copy yet)"),
        (status = 404, description = "No artwork of this kind", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    )
)]
async fn get_show_image(
    State(service): State<Option<ImageService>>,
    auth: AuthUser,
    query: SizeQuery,
    Path((id, kind)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let size = requested_size(query)?;
    let service =
        service.ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    checked_kind(&kind)?;
    let show_id = ShowId::parse_str(&id)?;
    assert_show_art(&service, &auth, show_id.clone()).await?;
    respond_kind(
        &service,
        service.resolve_show(&show_id, &kind),
        &id,
        &kind,
        size,
    )
    .await
}

/// Serve a season's artwork (poster / backdrop).
#[utoipa::path(
    get,
    path = "/api/v1/seasons/{id}/images/{kind}",
    tag = "shows",
    params(
        ("id" = String, Path, description = "Season id"),
        ("kind" = String, Path, description = "Artwork kind: poster | backdrop"),
        ("size" = Option<ArtworkSize>, Query, description = "thumb: JPEG from JPEG/PNG, fit within 320x480 (poster) or 640x360 (backdrop), no upscale or redirect. Omit for original."),
    ),
    responses(
        (status = 400, description = "Invalid size or kind", body = ErrorBody),
        (status = 503, description = "Cache unavailable or thumbnail queue full", body = ErrorBody),
        (status = 200, description = "JPEG thumbnail or original image", content(
            (ArtworkBytes = "image/jpeg"), (ArtworkBytes = "image/*")
        )),
        (status = 302, description = "Redirect to the origin URL (no cached copy yet)"),
        (status = 404, description = "No artwork of this kind", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    )
)]
async fn get_season_image(
    State(service): State<Option<ImageService>>,
    auth: AuthUser,
    query: SizeQuery,
    Path((id, kind)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let size = requested_size(query)?;
    let service =
        service.ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    checked_kind(&kind)?;
    let season_id = SeasonId::parse_str(&id)?;
    mariner_core::services::access::assert_season_grant(
        service.pool(),
        season_id.clone(),
        auth.is_admin(),
        &auth.id(),
    )
    .await?;
    // The grant check above is library-level; the show's rating must also pass
    // the parental ceiling.
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    mariner_core::services::parental::assert_season_viewable(
        service.pool(),
        restriction.as_ref(),
        season_id.clone(),
    )
    .await?;
    respond_kind(
        &service,
        service.resolve_season(&season_id, &kind),
        &id,
        &kind,
        size,
    )
    .await
}

/// Serve a person's headshot — cached bytes when the
/// cache holds them, otherwise a fill-through fetch or a 302 to the stored
/// origin URL. People carry a single `headshot` kind today.
#[utoipa::path(
    get,
    path = "/api/v1/people/{id}/images/{kind}",
    tag = "people",
    params(
        ("id" = String, Path, description = "Person id"),
        ("kind" = String, Path, description = "Artwork kind: headshot"),
        ("size" = Option<ArtworkSize>, Query, description = "thumb: JPEG from JPEG/PNG, fit within 192x288, no upscale or redirect. Omit for original."),
    ),
    responses(
        (status = 400, description = "Invalid size or kind", body = ErrorBody),
        (status = 503, description = "Cache unavailable or thumbnail queue full", body = ErrorBody),
        (status = 200, description = "JPEG thumbnail or original image", content(
            (ArtworkBytes = "image/jpeg"), (ArtworkBytes = "image/*")
        )),
        (status = 302, description = "Redirect to the origin URL (no cached copy yet)"),
        (status = 404, description = "No headshot for this person", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    )
)]
async fn get_person_image(
    State(state): State<AppState>,
    auth: AuthUser,
    query: SizeQuery,
    Path((id, kind)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let size = requested_size(query)?;
    let service = state
        .image_service
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    checked_person_kind(&kind)?;
    let person_id = PersonId::parse_str(&id)?;
    if size.is_some() {
        let viewer = auth.viewer(&state.library_service).await?;
        state
            .person_service
            .get_by_id(person_id.clone(), &viewer)
            .await?;
    }
    respond_kind(
        service,
        service.resolve_person(&person_id),
        &id,
        &kind,
        size,
    )
    .await
}

/// Turn a resolution into a response: serve cached bytes, or 302 to the
/// origin URL when there is no cached copy.
pub(crate) async fn respond(
    resolution: ImageResolution,
    subject_id: &str,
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
                // Kind routes retain their URL across provider corrections.
                .header(header::CACHE_CONTROL, "private, no-cache")
                .body(axum::body::Body::from(bytes))
                .map_err(|e| ApiError::Internal(format!("image response failed to build: {e}")))
        }
        ImageResolution::Redirect(url) => Response::builder()
            .status(StatusCode::FOUND)
            .header(header::CACHE_CONTROL, "private, no-cache")
            .header(header::LOCATION, url)
            .body(axum::body::Body::empty())
            .map_err(|e| ApiError::Internal(format!("redirect response failed to build: {e}"))),
        ImageResolution::NotFound => Err(ApiError::NotFound(format!(
            "no {kind} artwork for {subject_id}"
        ))),
    }
}

pub(crate) fn api_error(
    e: mariner_core::services::ImageServiceError,
    subject_id: &str,
    kind: &str,
) -> ApiError {
    match e {
        mariner_core::services::ImageServiceError::NotFound { .. } => {
            ApiError::NotFound(format!("no {kind} artwork for {subject_id}"))
        }
        mariner_core::services::ImageServiceError::NotAnImage { url, content_type } => {
            ApiError::BadGateway(format!(
                "origin {url} returned {content_type}, not an image"
            ))
        }
        // An unreachable origin or unusable URL is an upstream failure: 502,
        // mirroring NotAnImage, not a 500.
        mariner_core::services::ImageServiceError::FetchFailed { url, detail } => {
            ApiError::BadGateway(format!("origin fetch failed for {url}: {detail}"))
        }
        other => ApiError::Internal(other.to_string()),
    }
}

/// List every artwork variant of an item — the art picker's grid.
/// `selected` marks the current effective art: a promoted variant
/// (metadata override) even when it is not the provider's best-of-kind
/// row; without an override, the best-of-kind row the detail pages serve.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/images",
    tag = "items",
    params(
        ("id" = String, Path, description = "Media item id"),
    ),
    responses(
        (status = 200, description = "Artwork variants", body = Vec<ImageVariantResponse>),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    )
)]
async fn list_item_images(
    State(service): State<Option<ImageService>>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Vec<ImageVariantResponse>>, ApiError> {
    let service =
        service.ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    let item_id = ItemId::parse_str(&id)?;
    assert_item_art(&service, &auth, item_id.clone()).await?;
    let variants = service
        .variants(&item_id)
        .await
        .map_err(|e| api_error(e, &id, "images"))?;
    Ok(Json(
        variants
            .into_iter()
            .map(|(img, selected)| ImageVariantResponse::from_image(&img, &item_id, selected))
            .collect(),
    ))
}

/// Serve one specific artwork variant through the cache — the picker's
/// thumbnails. The row is authoritative: no kind fallback chain.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/images/variant/{image_id}",
    tag = "items",
    params(
        ("id" = String, Path, description = "Media item id"),
        ("image_id" = String, Path, description = "Image variant row id"),
    ),
    responses(
        (status = 200, description = "Image bytes (cached or freshly fetched)"),
        (status = 302, description = "Redirect to the origin URL (caching disabled)"),
        (status = 404, description = "Variant not found", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    )
)]
async fn get_item_image_variant(
    State(service): State<Option<ImageService>>,
    auth: AuthUser,
    Path((id, image_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let service =
        service.ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    let item_id = ItemId::parse_str(&id)?;
    let image_id = ImageId::parse_str(&image_id)?;
    assert_item_art(&service, &auth, item_id.clone()).await?;
    match service.resolve_variant(&item_id, &image_id).await {
        Ok(resolution) => respond(resolution, &id, "variant").await,
        Err(e) => Err(api_error(e, &id, "variant")),
    }
}

/// Promote an artwork variant to the item's effective art for its kind — the
/// picker's "use this one". Writes a metadata override (`poster_url` /
/// `backdrop_url`) so the choice survives re-enrichment and is never pruned
/// by the image maintenance pass.
#[utoipa::path(
    put,
    path = "/api/v1/items/{id}/images/{image_id}/select",
    tag = "items",
    params(
        ("id" = String, Path, description = "Media item id"),
        ("image_id" = String, Path, description = "Image variant row id"),
    ),
    responses(
        (status = 204, description = "Variant promoted — override written"),
        (status = 404, description = "Variant not found", body = ErrorBody),
        (status = 403, description = "Forbidden — admin only", body = ErrorBody),
        (status = 422, description = "Kind cannot be promoted or invalid value", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    )
)]
async fn select_item_image(
    State(service): State<Option<ImageService>>,
    State(overrides): State<OverrideService>,
    auth: AuthUser,
    Path((id, image_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let service =
        service.ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    crate::middleware::require_admin(&auth)?;
    let item_id = ItemId::parse_str(&id)?;
    let image_id = ImageId::parse_str(&image_id)?;
    assert_item_art(&service, &auth, item_id.clone()).await?;
    let row = service
        .variant(&item_id, &image_id)
        .await
        .map_err(|e| api_error(e, &id, "variant"))?
        .ok_or_else(|| {
            ApiError::NotFound(format!("no artwork variant {image_id} for item {id}"))
        })?;
    let field = match row.kind.as_str() {
        "poster" => "poster_url",
        "backdrop" => "backdrop_url",
        other => {
            return Err(ApiError::UnprocessableEntity(format!(
                "kind '{other}' cannot be promoted — pick a poster or backdrop"
            )));
        }
    };
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    overrides
        .apply(item_id, field, &row.url, restriction.as_ref())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::LibraryType;
    use mariner_core::NewMediaMetadata;
    use mariner_core::test_support::{
        TestDb, insert_media_metadata, now_secs, seed_item_image, seed_item_image_scored,
        seed_library, seed_media_item, seed_media_metadata, seed_person, seed_person_image,
        seed_person_with_headshot, test_db,
    };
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

    /// GET `uri` with the session cookie; `None` token = no cookie at all.
    ///
    /// Takes `&Router<>`: `Router::with_state` is generic, so the tests
    /// build `router.with_state(state)` with the state type inferred to ``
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

    /// PUT `uri` with the session cookie — the art picker's promote flow
    /// (`select` takes no body).
    async fn put(app: &Router, uri: &str, token: Option<&str>) -> Response {
        let mut builder = Request::builder().method("PUT").uri(uri);
        if let Some(token) = token {
            builder = builder.header("cookie", format!("mariner_session={token}"));
        }
        app.clone()
            .oneshot(builder.body(Body::empty()).expect("request body"))
            .await
            .expect("response")
    }

    #[tokio::test]
    async fn thumbnail_preserves_original_and_requires_auth() {
        let server = MockServer::start().await;
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(1000, 1500)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let original = png.into_inner();
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(original.clone(), "image/png"))
            .expect(1)
            .mount(&server)
            .await;
        let (state, token, db, _dir) = state_with_images().await;
        let app = router().with_state(state);
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        seed_media_metadata(&db.handle, &item.id, "Example Title").await;
        seed_item_image(&db.handle, &item.id, "poster", &server.uri()).await;
        let uri = format!("/api/v1/items/{}/images/poster", item.id);
        let thumb = format!("{uri}?size=thumb");
        let res = get(&app, &thumb, Some(&token)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CONTENT_TYPE], "image/jpeg");
        assert_eq!(res.headers()[header::CACHE_CONTROL], "private, no-cache");
        let bytes = body_bytes(res).await;
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (320, 480));
        assert_eq!(
            image::guess_format(&bytes).unwrap(),
            image::ImageFormat::Jpeg
        );
        assert_eq!(
            get(&app, &thumb, None).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            get(&app, &format!("{uri}?size=500"), Some(&token))
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            body_bytes(get(&app, &uri, Some(&token)).await).await,
            original
        );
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
        seed_item_image(&db.handle, &item.id, "poster", &origin).await;

        let uri = format!("/api/v1/items/{}/images/poster", item.id);

        let res = get(&app, &uri, Some(&token)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CACHE_CONTROL], "private, no-cache");
        assert_eq!(
            res.headers()
                .get(header::CONTENT_TYPE)
                .expect("content-type"),
            "image/png"
        );
        assert_eq!(body_bytes(res).await, PNG_BYTES);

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

    /// A standard user with no grant for the item's library gets the same 404
    /// as a missing item — the image routes are not a library-grant oracle.
    #[tokio::test]
    async fn get_image_for_ungranted_library_returns_404() {
        let (state, _admin_token, db, _cache_dir) = state_with_images().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/m/a.mkv").await;

        let viewer = state
            .user_service
            .create_user("viewer", "password", None, false)
            .await
            .expect("create standard user");
        let token = state
            .auth_service
            .create_session(viewer.id)
            .await
            .expect("create session");

        let app = router().with_state(state);
        for path in [
            format!("/api/v1/items/{}/images/poster", item.id),
            format!("/api/v1/items/{}/images/poster?size=thumb", item.id),
            format!("/api/v1/items/{}/images", item.id),
        ] {
            let res = get(&app, &path, Some(&token)).await;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "path {path}");
        }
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

    #[tokio::test]
    async fn list_item_images_returns_variants_with_selection() {
        let (state, token, db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        seed_media_metadata(&db.handle, &item.id, "Example Title").await;
        seed_item_image(
            &db.handle,
            &item.id,
            "poster",
            "https://example.com/posters/example_title-1.jpg",
        )
        .await;
        seed_item_image(
            &db.handle,
            &item.id,
            "poster",
            "https://example.com/posters/example_title-2.jpg",
        )
        .await;
        seed_item_image(
            &db.handle,
            &item.id,
            "backdrop",
            "https://example.com/backdrops/example_title.jpg",
        )
        .await;

        let res = get(
            &app,
            &format!("/api/v1/items/{}/images", item.id),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = crate::test_helpers::body_json(res).await;
        let variants = body.as_array().expect("variants array");
        assert_eq!(variants.len(), 3);

        for v in variants {
            let url = v["url"].as_str().expect("variant url");
            assert!(
                url.starts_with("/api/v1/items/") && url.contains("/images/variant/"),
                "variant url {url} is a local variant route"
            );
        }

        // Best-of-kind selects exactly one of the two equal posters (ties break
        // in `find_best_item_kind`'s ORDER BY); the lone backdrop is selected.
        let posters: Vec<_> = variants.iter().filter(|v| v["kind"] == "poster").collect();
        assert_eq!(posters.len(), 2);
        let selected_posters: Vec<_> = posters.iter().filter(|v| v["selected"] == true).collect();
        assert_eq!(selected_posters.len(), 1, "exactly one poster selected");
        assert_eq!(selected_posters[0]["kind"], "poster");

        let backdrop = variants
            .iter()
            .find(|v| v["kind"] == "backdrop")
            .expect("backdrop variant");
        assert_eq!(backdrop["selected"], true);
    }

    #[tokio::test]
    async fn get_variant_serves_specific_row_bytes() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/poster.png"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(PNG_BYTES.to_vec(), "image/png"))
            .expect(1) // the origin is hit once: the first GET fills the cache
            .mount(&server)
            .await;
        let origin = format!("{}{}", server.uri(), "/poster.png");

        let (state, token, db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        seed_media_metadata(&db.handle, &item.id, "Example Title").await;
        let image_id = seed_item_image(&db.handle, &item.id, "poster", &origin).await;

        let uri = format!("/api/v1/items/{}/images/variant/{image_id}", item.id);

        let res = get(&app, &uri, Some(&token)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::CONTENT_TYPE)
                .expect("content-type"),
            "image/png"
        );
        assert_eq!(body_bytes(res).await, PNG_BYTES);

        let res = get(&app, &uri, Some(&token)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_bytes(res).await, PNG_BYTES);
    }

    #[tokio::test]
    async fn get_variant_for_unknown_row_returns_404() {
        let (state, token, _db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let res = get(
            &app,
            &format!(
                "/api/v1/items/{}/images/variant/{}",
                ItemId::new(),
                ImageId::new()
            ),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = crate::test_helpers::body_json(res).await;
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn select_poster_variant_writes_override() {
        let (state, token, db, _cache_dir) = state_with_images().await;
        // Mount all three routers: the assertions read the override back
        // through metadata and item.
        let app = router()
            .merge(crate::routes::overrides::router())
            .merge(crate::routes::items::router())
            .with_state(state);

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        seed_media_metadata(&db.handle, &item.id, "Example Title").await;
        let poster_url = "https://example.com/posters/example_title-2.jpg";
        let poster_id = seed_item_image(&db.handle, &item.id, "poster", poster_url).await;
        seed_item_image(
            &db.handle,
            &item.id,
            "backdrop",
            "https://example.com/backdrops/example_title.jpg",
        )
        .await;

        let res = put(
            &app,
            &format!("/api/v1/items/{}/images/{poster_id}/select", item.id),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = get(
            &app,
            &format!("/api/v1/items/{}/metadata", item.id),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = crate::test_helpers::body_json(res).await;
        let poster_override = body["overrides"]
            .as_array()
            .expect("overrides array")
            .iter()
            .find(|o| o["field_name"] == "poster_url")
            .expect("poster_url override row");
        assert_eq!(poster_override["override_value"], poster_url);

        let res = get(&app, &format!("/api/v1/items/{}", item.id), Some(&token)).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = crate::test_helpers::body_json(res).await;
        assert!(
            body["poster_url"]
                .as_str()
                .expect("poster_url")
                .starts_with("/api/v1/items/"),
            "item poster_url is the local route"
        );
    }

    #[tokio::test]
    async fn select_backdrop_variant_writes_override() {
        let (state, token, db, _cache_dir) = state_with_images().await;
        // Mount all three routers: the assertions read the override back
        // through metadata and item.
        let app = router()
            .merge(crate::routes::overrides::router())
            .merge(crate::routes::items::router())
            .with_state(state);

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        seed_media_metadata(&db.handle, &item.id, "Example Title").await;
        // Two backdrops; the promoted one is the lower-scored, so the served
        // art must follow the override, not the best-of-kind row.
        let backdrop_url = "https://example.com/backdrops/example_title-pick.jpg";
        let backdrop_id =
            seed_item_image_scored(&db.handle, &item.id, "backdrop", backdrop_url, 5.0).await;
        seed_item_image_scored(
            &db.handle,
            &item.id,
            "backdrop",
            "https://example.com/backdrops/example_title-best.jpg",
            9.0,
        )
        .await;

        let res = put(
            &app,
            &format!("/api/v1/items/{}/images/{backdrop_id}/select", item.id),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = get(
            &app,
            &format!("/api/v1/items/{}/metadata", item.id),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = crate::test_helpers::body_json(res).await;
        let backdrop_override = body["overrides"]
            .as_array()
            .expect("overrides array")
            .iter()
            .find(|o| o["field_name"] == "backdrop_url")
            .expect("backdrop_url override row");
        assert_eq!(backdrop_override["override_value"], backdrop_url);

        let res = get(&app, &format!("/api/v1/items/{}", item.id), Some(&token)).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = crate::test_helpers::body_json(res).await;
        assert!(
            body["backdrop_url"]
                .as_str()
                .expect("backdrop_url")
                .starts_with("/api/v1/items/"),
            "item backdrop_url is the local route"
        );

        let res = get(
            &app,
            &format!("/api/v1/items/{}/images/backdrop", item.id),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FOUND);
        assert_eq!(
            res.headers().get(header::LOCATION).expect("location"),
            backdrop_url
        );
    }

    #[tokio::test]
    async fn select_still_variant_returns_422() {
        let (state, token, db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        let still_id = seed_item_image(
            &db.handle,
            &item.id,
            "still",
            "https://example.com/stills/example_title-1.jpg",
        )
        .await;

        let res = put(
            &app,
            &format!("/api/v1/items/{}/images/{still_id}/select", item.id),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = crate::test_helpers::body_json(res).await;
        assert_eq!(body["code"], "unprocessable_entity");
    }

    #[tokio::test]
    async fn select_unknown_variant_returns_404() {
        let (state, token, db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let res = put(
            &app,
            &format!(
                "/api/v1/items/{}/images/{}/select",
                ItemId::new(),
                ImageId::new()
            ),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        let other = seed_media_item(&db.handle, &lib.id, "/movies/dunkirk.mkv").await;
        let poster_id = seed_item_image(
            &db.handle,
            &item.id,
            "poster",
            "https://example.com/posters/example_title.jpg",
        )
        .await;

        let res = put(
            &app,
            &format!("/api/v1/items/{}/images/{poster_id}/select", other.id),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn get_person_headshot_serves_cached_bytes_after_first_request_fills_cache() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/headshot.png"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(PNG_BYTES.to_vec(), "image/png"))
            .expect(1) // the origin is hit once: the first request fills the cache
            .mount(&server)
            .await;
        let origin = format!("{}{}", server.uri(), "/headshot.png");

        let (state, token, db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let person = seed_person_with_headshot(&db.handle, "Test Person", &origin).await;
        seed_person_image(&db.handle, &person.id, &origin).await;

        let uri = format!("/api/v1/people/{}/images/headshot", person.id);

        let res = get(&app, &uri, Some(&token)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::CONTENT_TYPE)
                .expect("content-type"),
            "image/png"
        );
        assert_eq!(body_bytes(res).await, PNG_BYTES);

        let res = get(&app, &uri, Some(&token)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_bytes(res).await, PNG_BYTES);
    }

    #[tokio::test]
    async fn get_item_backdrop_serves_cached_bytes_after_first_request_fills_cache() {
        // Regression: the chain check fired whenever `fallback` was None — true
        // for a rowed backdrop too — so backdrops were never served.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/backdrop.png"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(PNG_BYTES.to_vec(), "image/png"))
            .expect(1) // the origin is hit once: the first request fills the cache
            .mount(&server)
            .await;
        let origin = format!("{}{}", server.uri(), "/backdrop.png");

        let (state, token, db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        seed_item_image(&db.handle, &item.id, "backdrop", &origin).await;

        let uri = format!("/api/v1/items/{}/images/backdrop", item.id);

        let res = get(&app, &uri, Some(&token)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::CONTENT_TYPE)
                .expect("content-type"),
            "image/png"
        );
        assert_eq!(body_bytes(res).await, PNG_BYTES);

        let res = get(&app, &uri, Some(&token)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_bytes(res).await, PNG_BYTES);
    }

    #[tokio::test]
    async fn get_person_headshot_without_row_redirects_to_stored_url() {
        let (state, token, db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let origin = "https://img.example/keanu.jpg";
        let person = seed_person_with_headshot(&db.handle, "Test Person", origin).await;

        let thumb = get(
            &app,
            &format!("/api/v1/people/{}/images/headshot?size=thumb", person.id),
            Some(&token),
        )
        .await;
        assert_eq!(thumb.status(), StatusCode::NOT_FOUND);
        assert!(!thumb.headers().contains_key(header::LOCATION));
        assert!(!String::from_utf8_lossy(&body_bytes(thumb).await).contains(origin));

        let res = get(
            &app,
            &format!("/api/v1/people/{}/images/headshot", person.id),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FOUND);
        assert_eq!(
            res.headers().get(header::LOCATION).expect("location"),
            origin
        );
    }

    #[tokio::test]
    async fn get_person_headshot_on_person_without_headshot_returns_404() {
        let (state, token, db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let person = seed_person(&db.handle, "No Photo").await;

        let res = get(
            &app,
            &format!("/api/v1/people/{}/images/headshot", person.id),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn get_person_headshot_with_unknown_kind_returns_400() {
        let (state, token, db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let person =
            seed_person_with_headshot(&db.handle, "Test Person", "https://img.example/keanu.jpg")
                .await;
        let res = get(
            &app,
            &format!("/api/v1/people/{}/images/poster", person.id),
            Some(&token),
        )
        .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn get_person_headshot_without_session_returns_401() {
        let (state, _token, db, _cache_dir) = state_with_images().await;
        let app = router().with_state(state);

        let person =
            seed_person_with_headshot(&db.handle, "Test Person", "https://img.example/keanu.jpg")
                .await;
        let res = get(
            &app,
            &format!("/api/v1/people/{}/images/headshot", person.id),
            None,
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}
