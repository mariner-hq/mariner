//! Artist & album endpoints — the music browse path: artists → albums → tracks.
//!
//! Tracks are ordinary `media_items` with `album_id` set; listings are paginated
//! and paginated as summary cards through the shared batch path.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{
    AlbumDetailResponse, AlbumResponse, ArtistDetailResponse, ArtistResponse, PageResponse,
    PaginatedItemsResponse,
};
use crate::routes::pagination::{EmbeddedPageParams, PaginationParams, clamp_pagination};
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::parental::ContentRestriction;
use mariner_core::{AlbumId, ArtistId};

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the artists and albums resources.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/artists", get(list_artists))
        .route("/api/v1/artists/page", get(list_artists_page))
        .route("/api/v1/artists/:id", get(get_artist))
        .route("/api/v1/artists/:id/albums", get(get_artist_albums))
        .route(
            "/api/v1/artists/:id/albums/page",
            get(get_artist_albums_page),
        )
        .route("/api/v1/artists/:id/items", get(get_artist_items))
        .route("/api/v1/albums/:id", get(get_album))
        .route("/api/v1/albums/:id/items", get(get_album_items))
}

/// List artists, ordered by name, each with its album count.
#[utoipa::path(
    get,
    path = "/api/v1/artists",
    responses(
        (status = 200, description = "All visible artists", body = [ArtistResponse]),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "music"
)]
pub async fn list_artists(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<Vec<ArtistResponse>>, ApiError> {
    visible_artists(&state, &auth, mariner_core::PageWindow::LEGACY_ALL)
        .await
        .map(Json)
}

/// One page of artists with album counts.
#[utoipa::path(
    get,
    path = "/api/v1/artists/page",
    params(PaginationParams),
    responses(
        (status = 200, description = "List of artists with album counts", body = PageResponse<ArtistResponse>),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "music"
)]
pub async fn list_artists_page(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PageResponse<ArtistResponse>>, ApiError> {
    let page = mariner_core::PageWindow::from(params);
    let rows = visible_artists(&state, &auth, page).await?;
    Ok(Json(PageResponse::from_rows(rows, page)))
}

async fn visible_artists(
    state: &crate::AppState,
    auth: &AuthUser,
    page: mariner_core::PageWindow,
) -> Result<Vec<ArtistResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let allowed = state
        .library_service
        .accessible_library_ids(auth.is_admin(), &auth.id())
        .await?;
    let artists = state
        .music_service
        .list_artists(restriction.as_ref(), allowed.as_deref(), page)
        .await?;
    let result = artists
        .iter()
        .map(|a| ArtistResponse::from_artist(&a.artist, a.album_count))
        .collect();
    Ok(result)
}

/// Get an artist with all albums, or pass offset or limit to page the albums.
#[utoipa::path(
    get,
    path = "/api/v1/artists/{id}",
    params(("id" = String, Path, description = "Artist id"), EmbeddedPageParams),
    responses(
        (status = 200, description = "Artist details with albums", body = ArtistDetailResponse),
        (status = 404, description = "Artist not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "music"
)]
pub async fn get_artist(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Query(params): Query<EmbeddedPageParams>,
    Path(id): Path<String>,
) -> Result<Json<ArtistDetailResponse>, ApiError> {
    let page = params.embedded_window();
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let allowed = state
        .library_service
        .accessible_library_ids(auth.is_admin(), &auth.id())
        .await?;
    let (artist, albums, total) = state
        .music_service
        .get_artist(
            ArtistId::parse_str(&id)?,
            restriction.as_ref(),
            allowed.as_deref(),
            page,
        )
        .await?;
    Ok(Json(ArtistDetailResponse::from_artist_and_albums(
        &artist,
        total,
        &albums[..albums.len().min(page.limit() as usize)],
        page.offset(),
    )))
}

/// List an artist's albums, ordered by year then title.
#[utoipa::path(
    get,
    path = "/api/v1/artists/{id}/albums",
    params(("id" = String, Path, description = "Artist id")),
    responses(
        (status = 200, description = "All visible albums", body = [AlbumResponse]),
        (status = 404, description = "Artist not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "music"
)]
pub async fn get_artist_albums(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Vec<AlbumResponse>>, ApiError> {
    visible_albums(&state, &auth, &id, mariner_core::PageWindow::LEGACY_ALL)
        .await
        .map(Json)
}

/// One page of albums for an artist.
#[utoipa::path(
    get,
    path = "/api/v1/artists/{id}/albums/page",
    params(("id" = String, Path, description = "Artist id"), PaginationParams),
    responses(
        (status = 200, description = "List of albums", body = PageResponse<AlbumResponse>),
        (status = 404, description = "Artist not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "music"
)]
pub async fn get_artist_albums_page(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    Path(id): Path<String>,
) -> Result<Json<PageResponse<AlbumResponse>>, ApiError> {
    let page = mariner_core::PageWindow::from(params);
    let rows = visible_albums(&state, &auth, &id, page).await?;
    Ok(Json(PageResponse::from_rows(rows, page)))
}

async fn visible_albums(
    state: &crate::AppState,
    auth: &AuthUser,
    id: &str,
    page: mariner_core::PageWindow,
) -> Result<Vec<AlbumResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let allowed = state
        .library_service
        .accessible_library_ids(auth.is_admin(), &auth.id())
        .await?;
    let (_, albums) = state
        .music_service
        .artist_albums(
            ArtistId::parse_str(id)?,
            restriction.as_ref(),
            allowed.as_deref(),
            page,
        )
        .await?;
    let result = albums.iter().map(AlbumResponse::from_album).collect();
    Ok(result)
}

/// List every track by an artist (across albums), paginated as summary cards,
/// ordered by album title then track number.
#[utoipa::path(
    get,
    path = "/api/v1/artists/{id}/items",
    params(
        ("id" = String, Path, description = "Artist id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated tracks with effective metadata", body = PaginatedItemsResponse),
        (status = 404, description = "Artist not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "music"
)]
pub async fn get_artist_items(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let allowed = state
        .library_service
        .accessible_library_ids(auth.is_admin(), &auth.id())
        .await?;
    let result = state
        .music_service
        .list_artist_items(
            ArtistId::parse_str(&id)?,
            offset,
            limit,
            restriction.as_ref(),
            Some(auth.id()),
            allowed.as_deref(),
        )
        .await?;
    Ok(Json(PaginatedItemsResponse::from_result_localized(
        result,
        &auth.ui_language,
    )))
}

/// Get an album with its artist.
#[utoipa::path(
    get,
    path = "/api/v1/albums/{id}",
    params(("id" = String, Path, description = "Album id")),
    responses(
        (status = 200, description = "Album details with artist", body = AlbumDetailResponse),
        (status = 404, description = "Album not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "music"
)]
pub async fn get_album(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<AlbumDetailResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let allowed = state
        .library_service
        .accessible_library_ids(auth.is_admin(), &auth.id())
        .await?;
    let (album, artist) = state
        .music_service
        .get_album(
            AlbumId::parse_str(&id)?,
            restriction.as_ref(),
            allowed.as_deref(),
        )
        .await?;
    Ok(Json(AlbumDetailResponse::from_album_and_artist(
        &album, &artist,
    )))
}

/// List an album's tracks, paginated as summary cards, ordered by track
/// number.
#[utoipa::path(
    get,
    path = "/api/v1/albums/{id}/items",
    params(
        ("id" = String, Path, description = "Album id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated tracks with effective metadata", body = PaginatedItemsResponse),
        (status = 404, description = "Album not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "music"
)]
pub async fn get_album_items(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let allowed = state
        .library_service
        .accessible_library_ids(auth.is_admin(), &auth.id())
        .await?;
    let result = state
        .music_service
        .list_album_items(
            AlbumId::parse_str(&id)?,
            offset,
            limit,
            restriction.as_ref(),
            Some(auth.id()),
            allowed.as_deref(),
        )
        .await?;
    Ok(Json(PaginatedItemsResponse::from_result_localized(
        result,
        &auth.ui_language,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use crate::test_helpers::standard_user_state;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::ItemId;
    use mariner_core::LibraryType;
    use mariner_core::NewAlbum;
    use mariner_core::NewArtist;
    use mariner_core::test_support::now_secs;
    use mariner_core::write_actor::WriteActorHandle;
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    async fn seed_artist(
        handle: &WriteActorHandle,
        _pool: &SqlitePool,
    ) -> (String, String, ItemId) {
        let t = now_secs();
        let artist = mariner_core::test_support::insert_artist(
            handle,
            &NewArtist::builder()
                .name("Beethoven".to_owned())
                .provider_id(Some("mb-1".to_owned()))
                .provider(Some("musicbrainz".to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewArtist"),
        )
        .await
        .expect("seed artist");
        let album = mariner_core::test_support::insert_album(
            handle,
            &NewAlbum::builder()
                .artist_id(artist.id.clone())
                .title("Symphony No. 9".to_owned())
                .year(Some(1824))
                .provider_id(Some("mb-a1".to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewAlbum"),
        )
        .await
        .expect("seed album");
        let lib =
            mariner_core::test_support::seed_library(handle, "Music", LibraryType::Music, "").await;
        let track = mariner_core::test_support::seed_media_item_with(
            handle,
            &lib.id,
            "/music/beethoven/symphony9/01-ode-to-joy.flac",
            mariner_core::test_support::SeedMediaItemOptions {
                size: 1_000,
                album_id: Some(album.id.clone()),
                track_number: Some(1),
                ..Default::default()
            },
        )
        .await;
        (artist.id.to_string(), album.id.to_string(), track.id)
    }

    #[tokio::test]
    async fn artist_and_album_browsing() {
        let (state, token, _db) = authenticated_test_state().await;
        let (artist_id, album_id, track_id) = seed_artist(&_db.handle, &_db.pool).await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/artists/page")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["items"].as_array().unwrap().len(), 1);
        assert_eq!(body["items"][0]["name"], "Beethoven");
        assert_eq!(body["items"][0]["album_count"], 1);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/artists/{artist_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["artist"]["name"], "Beethoven");
        assert_eq!(body["albums"].as_array().unwrap().len(), 1);
        assert_eq!(body["albums"][0]["title"], "Symphony No. 9");

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/artists/{artist_id}/albums/page"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["items"].as_array().unwrap().len(), 1);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/artists/{artist_id}/items"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["track_number"], 1);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/albums/{album_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["album"]["title"], "Symphony No. 9");
        assert_eq!(body["album"]["year"], 1824);
        assert_eq!(body["artist"]["name"], "Beethoven");

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/albums/{album_id}/items"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["id"], track_id.to_string());
    }

    #[tokio::test]
    async fn music_endpoints_return_404_for_nonexistent_ids() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        for path in [
            "/api/v1/artists/00000000-0000-4000-8000-000000000000",
            "/api/v1/artists/00000000-0000-4000-8000-000000000000/albums",
            "/api/v1/artists/00000000-0000-4000-8000-000000000000/items",
            "/api/v1/albums/00000000-0000-4000-8000-000000000000",
            "/api/v1/albums/00000000-0000-4000-8000-000000000000/items",
        ] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "path {path}");
        }
    }

    #[tokio::test]
    async fn standard_user_with_no_grants_sees_no_music_metadata() {
        let db = mariner_core::test_support::test_db().await;
        let (artist_id, album_id, _track) = seed_artist(&db.handle, &db.pool).await;

        // A standard account granted nothing: every artist/album read looks missing.
        let (state, token) = standard_user_state(&db, &[], None).await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/artists/page")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(
            body["items"].as_array().unwrap().len(),
            0,
            "a viewer granted no music library sees an empty artist list"
        );

        for path in [
            format!("/api/v1/artists/{artist_id}"),
            format!("/api/v1/artists/{artist_id}/albums"),
            format!("/api/v1/artists/{artist_id}/items"),
            format!("/api/v1/albums/{album_id}"),
            format!("/api/v1/albums/{album_id}/items"),
        ] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(&path)
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                res.status(),
                StatusCode::NOT_FOUND,
                "ungranted music read {path} must look missing"
            );
        }
    }
}
