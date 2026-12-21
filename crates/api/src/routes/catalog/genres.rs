//! Genre browsing: list, detail, and paginated items. Responses use DTOs distinct
//! from the internal domain structs so schema changes never break the API.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{GenreResponse, PaginatedLibraryItemsResponse};
use crate::routes::pagination::{PaginationParams, clamp_pagination};
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::GenreId;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the genres resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/genres", get(list_genres))
        .route("/api/v1/genres/:id", get(get_genre))
        .route("/api/v1/genres/:id/items", get(get_genre_items))
}

/// List all genres.
///
/// Returns every genre ordered by name, each with the count of tagged media
/// items it contains. Scoped to the viewer: a genre with no entry inside the
/// viewer's granted libraries (or within their content ceiling) is omitted.
#[utoipa::path(
    get,
    path = "/api/v1/genres",
    responses(
        (status = 200, description = "List of genres", body = Vec<GenreResponse>),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "genres"
)]
pub async fn list_genres(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<Vec<GenreResponse>>, ApiError> {
    let viewer = auth.viewer(&state.library_service).await?;
    let genres = state.genre_service.list_all(&viewer).await?;

    let result = genres
        .iter()
        .map(|g| GenreResponse::from_genre(&g.genre, g.item_count, g.artwork.as_ref()))
        .collect();

    Ok(Json(result))
}

/// Get a single genre by its id.
///
/// Returns detailed information including the count of tagged media items.
/// A genre with no entry the viewer may see is reported as not found.
#[utoipa::path(
    get,
    path = "/api/v1/genres/{id}",
    responses(
        (status = 200, description = "Genre details", body = GenreResponse),
        (status = 404, description = "Genre not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "genres"
)]
pub async fn get_genre(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<GenreResponse>, ApiError> {
    let viewer = auth.viewer(&state.library_service).await?;
    let g = state
        .genre_service
        .get_by_id(GenreId::parse_str(&id)?, &viewer)
        .await?;

    Ok(Json(GenreResponse::from_genre(
        &g.genre,
        g.item_count,
        g.artwork.as_ref(),
    )))
}

/// Get paginated media items and shows tagged with a genre.
///
/// Each entry is a movie/track with effective metadata (provider values with
/// any manual overrides layered on top) or a TV show — episodes never surface
/// directly, they roll up into their show (same semantic as search). Entries
/// are ordered by title across the combined items+shows union.
#[utoipa::path(
    get,
    path = "/api/v1/genres/{id}/items",
    params(
        ("id" = String, Path, description = "Genre id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Structured library entries", body = PaginatedLibraryItemsResponse),
        (status = 404, description = "Genre not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "genres"
)]
pub async fn get_genre_items(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(genre_id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedLibraryItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let viewer = auth.viewer(&state.library_service).await?;
    let result = state
        .browse_service
        .list_genre_items(GenreId::parse_str(&genre_id)?, offset, limit, &viewer)
        .await?;

    Ok(Json(PaginatedLibraryItemsResponse::from_result_localized(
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
    use mariner_core::Library;
    use mariner_core::LibraryType;
    use mariner_core::NewMediaItemGenre;
    use mariner_core::NewMediaMetadata;
    use mariner_core::test_support::now_secs;
    use mariner_core::write_actor::WriteActorHandle;
    use mariner_core::{ItemId, LibraryId, SeasonId};
    use tower::util::ServiceExt;

    async fn seed_library(handle: &WriteActorHandle) -> Library {
        let t = now_secs();
        mariner_core::test_support::seed_library(
            handle,
            &format!("test_lib_genre_api_{t}"),
            LibraryType::Movie,
            "",
        )
        .await
    }

    async fn seed_item(handle: &WriteActorHandle, library_id: LibraryId) -> ItemId {
        let t = now_secs();
        let item = mariner_core::test_support::seed_media_item(
            handle,
            &library_id,
            &format!("/tmp/test_{}.mkv", t),
        )
        .await;
        item.id
    }

    async fn seed_item_at(handle: &WriteActorHandle, library_id: LibraryId, path: &str) -> ItemId {
        mariner_core::test_support::seed_media_item(handle, &library_id, path)
            .await
            .id
    }

    async fn seed_metadata(handle: &WriteActorHandle, media_item_id: ItemId, title: &str) {
        let t = now_secs();
        mariner_core::test_support::insert_media_metadata(
            handle,
            &NewMediaMetadata::builder()
                .media_item_id(media_item_id)
                .title(title.to_owned())
                .year(Some(2024))
                .runtime(None)
                .overview(None)
                .poster_url(None)
                .provider_id(Some("test".to_owned()))
                .provider(Some("stub".to_owned()))
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed metadata");
    }

    async fn seed_genre(handle: &WriteActorHandle, name: &str) -> mariner_core::Genre {
        mariner_core::test_support::seed_genre(handle, name).await
    }

    async fn seed_tv_library(handle: &WriteActorHandle) -> Library {
        let t = now_secs();
        mariner_core::test_support::seed_library(
            handle,
            &format!("test_lib_genre_tv_{t}"),
            LibraryType::Tv,
            "",
        )
        .await
    }

    async fn seed_episode(
        handle: &WriteActorHandle,
        library_id: LibraryId,
        season_id: SeasonId,
        title: &str,
        path: &str,
    ) -> ItemId {
        let t = now_secs();
        let ep = mariner_core::test_support::seed_media_item_with(
            handle,
            &library_id,
            path,
            mariner_core::test_support::SeedMediaItemOptions {
                size: 1_000,
                season_id: Some(season_id),
                episode_number: Some(1),
                ..Default::default()
            },
        )
        .await;
        mariner_core::test_support::insert_media_metadata(
            handle,
            &NewMediaMetadata::builder()
                .media_item_id(ep.id.clone())
                .title(title.to_owned())
                .year(Some(2024))
                .runtime(Some(45))
                .overview(None)
                .poster_url(None)
                .provider_id(None)
                .provider(None)
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid metadata"),
        )
        .await
        .expect("seed episode metadata");
        ep.id
    }

    #[tokio::test]
    async fn list_genres_returns_empty_array_when_none() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/genres")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(body.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn list_genres_returns_all_with_item_counts() {
        let (state, token, _db) = authenticated_test_state().await;
        let lib = seed_library(&_db.handle).await;
        let item_id = seed_item(&_db.handle, lib.id).await;

        let action = seed_genre(&_db.handle, "Action").await;
        let comedy = seed_genre(&_db.handle, "Comedy").await;

        let t = now_secs();
        mariner_core::test_support::tag_genre(
            &_db.handle,
            &NewMediaItemGenre {
                media_item_id: item_id.clone(),
                genre_id: action.id,
                created_at: t,
            },
        )
        .await
        .expect("tag action");
        mariner_core::test_support::tag_genre(
            &_db.handle,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: comedy.id,
                created_at: t,
            },
        )
        .await
        .expect("tag comedy");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/genres")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let genres = body.as_array().unwrap();
        assert_eq!(genres.len(), 2);

        assert_eq!(genres[0]["name"], "Action");
        assert_eq!(genres[0]["item_count"], 1);
        assert_eq!(genres[1]["name"], "Comedy");
        assert_eq!(genres[1]["item_count"], 1);
    }

    #[tokio::test]
    async fn list_genres_reports_canonical_key_and_merged_counts() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle).await;
        let item_a = seed_item_at(&db.handle, lib.id.clone(), "/movies/merged_a.mkv").await;
        let item_b = seed_item_at(&db.handle, lib.id, "/movies/merged_b.mkv").await;
        let action = seed_genre(&db.handle, "Action").await;
        let t = now_secs();
        for item_id in [item_a, item_b] {
            mariner_core::test_support::tag_genre(
                &db.handle,
                &NewMediaItemGenre {
                    media_item_id: item_id,
                    genre_id: action.id.clone(),
                    created_at: t,
                },
            )
            .await
            .expect("tag item");
        }
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/genres")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let genres = body.as_array().unwrap();
        assert_eq!(genres.len(), 1);
        assert_eq!(genres[0]["key"], "action");
        assert_eq!(genres[0]["name"], "Action");
        assert_eq!(
            genres[0]["item_count"], 2,
            "counts merge on one canonical row"
        );
    }

    #[tokio::test]
    async fn get_genre_returns_genre_by_id() {
        let (state, token, _db) = authenticated_test_state().await;
        let lib = seed_library(&_db.handle).await;
        let item_id = seed_item(&_db.handle, lib.id).await;

        let genre = seed_genre(&_db.handle, "Sci-Fi").await;
        let t = now_secs();
        mariner_core::test_support::tag_genre(
            &_db.handle,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id.clone(),
                created_at: t,
            },
        )
        .await
        .expect("tag");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/genres/{}", genre.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["id"], genre.id.to_string());
        assert_eq!(body["name"], "Science Fiction");
        assert_eq!(body["key"], "science_fiction");
        assert_eq!(body["item_count"], 1);
    }

    #[tokio::test]
    async fn get_genre_returns_404_for_nonexistent_id() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/genres/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = body_json(res).await;
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn genre_items_returns_paginated_items_with_metadata() {
        let (state, token, _db) = authenticated_test_state().await;
        let lib = seed_library(&_db.handle).await;
        let item_id = seed_item(&_db.handle, lib.id).await;
        seed_metadata(&_db.handle, item_id.clone(), "Example Title").await;

        let genre = seed_genre(&_db.handle, "Action").await;
        let t = now_secs();
        mariner_core::test_support::tag_genre(
            &_db.handle,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id.clone(),
                created_at: t,
            },
        )
        .await
        .expect("tag");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/genres/{}/items", genre.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["offset"], 0);
        assert_eq!(body["limit"], 20);
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["item"]["title"], "Example Title");
    }

    #[tokio::test]
    async fn genre_items_returns_404_for_nonexistent_genre() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/genres/00000000-0000-4000-8000-000000000000/items")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = body_json(res).await;
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn genre_items_returns_empty_items_when_no_tags() {
        let (state, token, _db) = authenticated_test_state().await;
        let genre = seed_genre(&_db.handle, "EmptyGenre").await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/genres/{}/items", genre.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 0);
        assert!(body["items"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn genre_items_roll_episodes_up_into_their_show() {
        let (state, token, _db) = authenticated_test_state().await;
        let tv_lib = seed_tv_library(&_db.handle).await;
        let show = mariner_core::test_support::seed_tv_show(
            &_db.handle,
            &tv_lib.id,
            "Example Title",
            None,
        )
        .await;
        let season = mariner_core::test_support::seed_tv_season(&_db.handle, &show.id, 1).await;
        let ep = seed_episode(
            &_db.handle,
            tv_lib.id,
            season.id,
            "Pilot",
            "/tv/example_title/s01e01.mkv",
        )
        .await;

        let genre = seed_genre(&_db.handle, "Sci-Fi").await;
        let t = now_secs();
        mariner_core::test_support::tag_genre(
            &_db.handle,
            &NewMediaItemGenre {
                media_item_id: ep,
                genre_id: genre.id.clone(),
                created_at: t,
            },
        )
        .await
        .expect("tag episode");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/genres/{}/items", genre.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1, "the show counts once, not per episode");
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["kind"], "tv");
        assert_eq!(items[0]["show"]["title"], "Example Title");
        let seasons = items[0]["seasons"].as_array().unwrap();
        assert_eq!(seasons.len(), 1);
        let episodes = seasons[0]["episodes"].as_array().unwrap();
        assert_eq!(episodes.len(), 1);
        assert_eq!(episodes[0]["title"], "Pilot");
    }

    #[tokio::test]
    async fn genre_items_hides_restricted_shows_from_restricted_kids() {
        let (state, admin_token, _db) = authenticated_test_state().await;
        let tv_lib = seed_tv_library(&_db.handle).await;
        let show = mariner_core::test_support::seed_tv_show(
            &_db.handle,
            &tv_lib.id,
            "R-rated Genre Show",
            Some("R"),
        )
        .await;
        let season = mariner_core::test_support::seed_tv_season(&_db.handle, &show.id, 1).await;
        let ep = seed_episode(
            &_db.handle,
            tv_lib.id,
            season.id,
            "Pilot",
            "/tv/rrated_genre/s01e01.mkv",
        )
        .await;
        let genre = seed_genre(&_db.handle, "Horror").await;
        let t = now_secs();
        mariner_core::test_support::tag_genre(
            &_db.handle,
            &NewMediaItemGenre {
                media_item_id: ep,
                genre_id: genre.id.clone(),
                created_at: t,
            },
        )
        .await
        .expect("tag episode");

        let kid = state
            .user_service
            .create_user("kid", "kidpass1", None, false)
            .await
            .expect("create kid");
        state
            .user_service
            .update_user(kid.id.clone(), None, false, Some("PG-13"), None)
            .await
            .expect("set restriction");
        let kid_token = state
            .auth_service
            .create_session(kid.id)
            .await
            .expect("kid session");
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/genres/{}/items", genre.id))
                    .header("cookie", format!("mariner_session={kid_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 0, "restricted show must not count");
        assert_eq!(body["items"].as_array().unwrap().len(), 0);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/genres/{}/items", genre.id))
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["show"]["title"], "R-rated Genre Show");
    }

    #[tokio::test]
    async fn genre_items_paginates_combined_items_and_shows_in_title_order() {
        let (state, token, _db) = authenticated_test_state().await;
        let genre = seed_genre(&_db.handle, "Action").await;

        let movie_lib = seed_library(&_db.handle).await;
        let m1 = seed_item_at(&_db.handle, movie_lib.id.clone(), "/movies/delta_genre.mkv").await;
        seed_metadata(&_db.handle, m1.clone(), "Delta Movie").await;
        let m2 = seed_item_at(&_db.handle, movie_lib.id, "/movies/gamma_genre.mkv").await;
        seed_metadata(&_db.handle, m2.clone(), "Gamma Movie").await;

        let tv_lib = seed_tv_library(&_db.handle).await;
        let s1 =
            mariner_core::test_support::seed_tv_show(&_db.handle, &tv_lib.id, "Alpha Show", None)
                .await;
        let season1 = mariner_core::test_support::seed_tv_season(&_db.handle, &s1.id, 1).await;
        let e1 = seed_episode(
            &_db.handle,
            tv_lib.id.clone(),
            season1.id,
            "Pilot",
            "/tv/alpha/s01e01.mkv",
        )
        .await;
        let s2 =
            mariner_core::test_support::seed_tv_show(&_db.handle, &tv_lib.id, "Beta Show", None)
                .await;
        let season2 = mariner_core::test_support::seed_tv_season(&_db.handle, &s2.id, 1).await;
        let e2 = seed_episode(
            &_db.handle,
            tv_lib.id,
            season2.id,
            "Pilot",
            "/tv/beta/s01e01.mkv",
        )
        .await;

        let t = now_secs();
        for item in [m1, m2, e1, e2] {
            mariner_core::test_support::tag_genre(
                &_db.handle,
                &NewMediaItemGenre {
                    media_item_id: item,
                    genre_id: genre.id.clone(),
                    created_at: t,
                },
            )
            .await
            .expect("tag");
        }
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/genres/{}/items?limit=2", genre.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 4, "union total counts items + shows");
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["show"]["title"], "Alpha Show");
        assert_eq!(items[1]["show"]["title"], "Beta Show");

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/genres/{}/items?limit=2&offset=2",
                        genre.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 4);
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["item"]["title"], "Delta Movie");
        assert_eq!(items[1]["item"]["title"], "Gamma Movie");
    }

    /// A named movie library — two calls in one test must not collide on the
    /// UNIQUE library name the timestamp-based helper would produce.
    async fn seed_named_movie_library(handle: &WriteActorHandle, name: &str) -> Library {
        mariner_core::test_support::seed_library(handle, name, LibraryType::Movie, "").await
    }

    async fn tag_item_with_genre(
        handle: &WriteActorHandle,
        item_id: ItemId,
        genre: &mariner_core::Genre,
    ) {
        mariner_core::test_support::tag_genre(
            handle,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id.clone(),
                created_at: now_secs(),
            },
        )
        .await
        .expect("tag genre");
    }

    /// Seed an item carrying a content rating — the restriction fixtures.
    async fn seed_item_with_rating(
        handle: &WriteActorHandle,
        library_id: LibraryId,
        path: &str,
        rating: &str,
    ) -> ItemId {
        let item_id = seed_item_at(handle, library_id, path).await;
        let t = now_secs();
        mariner_core::test_support::insert_media_metadata(
            handle,
            &NewMediaMetadata::builder()
                .media_item_id(item_id.clone())
                .title("Rated".to_owned())
                .content_rating(Some(rating.to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed rated metadata");
        item_id
    }

    #[tokio::test]
    async fn list_genres_is_scoped_to_granted_libraries() {
        let db = mariner_core::test_support::test_db().await;
        let granted = seed_named_movie_library(&db.handle, "genres_granted").await;
        let hidden = seed_named_movie_library(&db.handle, "genres_hidden").await;
        let visible_genre = seed_genre(&db.handle, "Comedy").await;
        let hidden_genre = seed_genre(&db.handle, "Horror").await;
        let visible_item = seed_item(&db.handle, granted.id.clone()).await;
        let hidden_item = seed_item(&db.handle, hidden.id.clone()).await;
        tag_item_with_genre(&db.handle, visible_item, &visible_genre).await;
        tag_item_with_genre(&db.handle, hidden_item, &hidden_genre).await;

        let (state, token) =
            standard_user_state(&db, std::slice::from_ref(&granted.id), None).await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/genres")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let genres = body.as_array().unwrap();
        assert_eq!(
            genres.len(),
            1,
            "only the granted library's genre is listed"
        );
        assert_eq!(genres[0]["name"], "Comedy");
        assert_eq!(genres[0]["item_count"], 1);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/genres/{}", hidden_genre.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn list_genres_returns_a_representative_poster() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_named_movie_library(&db.handle, "genres_art").await;
        let item = seed_item_at(&db.handle, lib.id.clone(), "/movies/art.mkv").await;
        let t = now_secs();
        mariner_core::test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.clone())
                .title("Art Movie".to_owned())
                .poster_url(Some("https://example.test/poster.jpg".to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid metadata"),
        )
        .await
        .expect("insert metadata");
        let genre = seed_genre(&db.handle, "Arthouse").await;
        tag_item_with_genre(&db.handle, item.clone(), &genre).await;

        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/genres")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let entry = body
            .as_array()
            .unwrap()
            .iter()
            .find(|genre| genre["name"] == "Arthouse")
            .expect("genre present");
        assert_eq!(
            entry["image_url"],
            format!("/api/v1/items/{}/images/poster", item)
        );
    }

    #[tokio::test]
    async fn list_genres_hides_genres_with_only_restricted_content() {
        let db = mariner_core::test_support::test_db().await;
        let lib = seed_named_movie_library(&db.handle, "genres_restricted").await;
        let genre = seed_genre(&db.handle, "Horror").await;
        let item =
            seed_item_with_rating(&db.handle, lib.id.clone(), "/movies/scary.mkv", "R").await;
        tag_item_with_genre(&db.handle, item, &genre).await;

        let (state, token) =
            standard_user_state(&db, std::slice::from_ref(&lib.id), Some("PG-13")).await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/genres")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(
            body_json(res).await.as_array().unwrap().is_empty(),
            "a genre whose only content is above the ceiling is hidden"
        );

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/genres/{}", genre.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}
