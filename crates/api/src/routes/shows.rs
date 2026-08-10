//! Show & season endpoints (MAR-017) — the show-centric TV browse path:
//! shows → seasons → episodes.
//!
//! Episodes are ordinary `media_items` with `season_id` set; listings are
//! paginated and fully enriched through the shared batch path.

use crate::error::ApiError;
use crate::middleware::{require_admin, AuthUser};
use crate::routes::dto::{
    PaginatedItemsResponse, SeasonDetailResponse, SeasonResponse, ShowDetailResponse, ShowResponse,
};
use crate::routes::pagination::{clamp_pagination, PaginationParams};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use mariner_core::domain::{LibraryId, SeasonId, ShowId};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{EnrichmentService, ShowService};
use serde::Deserialize;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Query parameters for the shows listing.
#[derive(Debug, Deserialize)]
pub struct ShowsQuery {
    /// Restrict to shows belonging to this library.
    pub library_id: Option<String>,
}

/// Routes for the shows and seasons resources.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/shows", get(list_shows))
        .route("/api/v1/shows/:id", get(get_show))
        .route("/api/v1/shows/:id/seasons", get(get_show_seasons))
        .route("/api/v1/shows/:id/items", get(get_show_items))
        .route("/api/v1/shows/:id/enrich", post(enrich_show))
        .route("/api/v1/seasons/:id", get(get_season))
        .route("/api/v1/seasons/:id/items", get(get_season_items))
}

/// List shows — optionally filtered to one library — ordered by title, each
/// with its episode count.
#[utoipa::path(
    get,
    path = "/api/v1/shows",
    params(("library_id" = Option<String>, Query, description = "Restrict to shows in this library")),
    responses(
        (status = 200, description = "List of shows with episode counts", body = Vec<ShowResponse>),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "shows"
)]
pub async fn list_shows(
    State(service): State<ShowService>,
    _auth: AuthUser,
    Query(query): Query<ShowsQuery>,
) -> Result<Json<Vec<ShowResponse>>, ApiError> {
    let library_id = query
        .library_id
        .as_deref()
        .map(LibraryId::parse_str)
        .transpose()?;
    let shows = service.list_shows(library_id).await?;
    let result = shows
        .iter()
        .map(|s| ShowResponse::from_show(&s.show, s.episode_count))
        .collect();
    Ok(Json(result))
}

/// Get a show with its seasons and episode count.
#[utoipa::path(
    get,
    path = "/api/v1/shows/{id}",
    params(("id" = String, Path, description = "Show id")),
    responses(
        (status = 200, description = "Show details with seasons", body = ShowDetailResponse),
        (status = 404, description = "Show not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "shows"
)]
pub async fn get_show(
    State(service): State<ShowService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<ShowDetailResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let detail = service
        .get_show(ShowId::parse_str(&id)?, restriction.as_ref())
        .await?;
    Ok(Json(ShowDetailResponse::from_detail(&detail)))
}

/// List a show's seasons, ordered by season number.
#[utoipa::path(
    get,
    path = "/api/v1/shows/{id}/seasons",
    params(("id" = String, Path, description = "Show id")),
    responses(
        (status = 200, description = "List of seasons", body = Vec<SeasonResponse>),
        (status = 404, description = "Show not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "shows"
)]
pub async fn get_show_seasons(
    State(service): State<ShowService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Vec<SeasonResponse>>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let detail = service
        .get_show(ShowId::parse_str(&id)?, restriction.as_ref())
        .await?;
    let result = detail
        .seasons
        .iter()
        .map(SeasonResponse::from_season)
        .collect();
    Ok(Json(result))
}

/// List every episode of a show (across all seasons), paginated and fully
/// enriched, ordered by season number then episode number.
#[utoipa::path(
    get,
    path = "/api/v1/shows/{id}/items",
    params(
        ("id" = String, Path, description = "Show id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated episodes with effective metadata", body = PaginatedItemsResponse),
        (status = 404, description = "Show not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "shows"
)]
pub async fn get_show_items(
    State(service): State<ShowService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let result = service
        .list_show_items(ShowId::parse_str(&id)?, offset, limit, restriction.as_ref())
        .await?;
    Ok(Json(PaginatedItemsResponse::from_result(result)))
}

/// Get a season with its parent show.
#[utoipa::path(
    get,
    path = "/api/v1/seasons/{id}",
    params(("id" = String, Path, description = "Season id")),
    responses(
        (status = 200, description = "Season details with parent show", body = SeasonDetailResponse),
        (status = 404, description = "Season not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "shows"
)]
pub async fn get_season(
    State(service): State<ShowService>,
    _auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<SeasonDetailResponse>, ApiError> {
    let (season, show) = service.get_season(SeasonId::parse_str(&id)?).await?;
    Ok(Json(SeasonDetailResponse::from_season_and_show(
        &season, &show,
    )))
}

/// List a season's episodes, paginated and fully enriched, ordered by episode
/// number.
#[utoipa::path(
    get,
    path = "/api/v1/seasons/{id}/items",
    params(
        ("id" = String, Path, description = "Season id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated episodes with effective metadata", body = PaginatedItemsResponse),
        (status = 404, description = "Season not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "shows"
)]
pub async fn get_season_items(
    State(service): State<ShowService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let result = service
        .list_season_items(
            SeasonId::parse_str(&id)?,
            offset,
            limit,
            restriction.as_ref(),
        )
        .await?;
    Ok(Json(PaginatedItemsResponse::from_result(result)))
}

/// Admin-triggered show enrichment — re-fetches provider metadata for a show
/// and its seasons without checking the deduplication set.
#[utoipa::path(
    post,
    path = "/api/v1/shows/{id}/enrich",
    params(("id" = String, Path, description = "Show id")),
    responses(
        (status = 202, description = "Enrichment queued"),
        (status = 404, description = "Show not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 503, description = "Enrichment not configured", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "shows"
)]
pub async fn enrich_show(
    State(service): State<Option<EnrichmentService>>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    let svc = service.ok_or_else(|| {
        ApiError::ServiceUnavailable("no metadata providers configured".to_owned())
    })?;
    let show_id = ShowId::parse_str(&id)?;
    // Enqueue through the enrichment pool — same worker pool as batch scans.
    svc.enqueue_show(show_id).await.map_err(|e| {
        tracing::warn!(error = %e, "failed to enqueue show enrichment");
        ApiError::Internal("failed to enqueue show enrichment".to_owned())
    })?;
    Ok(StatusCode::ACCEPTED)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::domain::ItemId;
    use mariner_core::models::library::LibraryType;
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::tv_season::{self, NewTvSeason};
    use mariner_core::models::tv_show::{self, NewTvShow};
    use mariner_core::test_support::{now_secs, test_pool};
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn seed_show(pool: &SqlitePool) -> (String, String, ItemId) {
        let t = now_secs();
        let lib = mariner_core::test_support::seed_library(pool, "TV", LibraryType::Tv, "").await;
        let show = tv_show::insert(
            pool,
            &NewTvShow {
                library_id: lib.id.clone(),
                title: "The Show".to_owned(),
                provider_id: Some("tvdb-1".to_owned()),
                provider: Some("tvdb".to_owned()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed show");
        let season = tv_season::insert(
            pool,
            &NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: Some("tvdb-s1".to_owned()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed season");
        let episode = media_item::insert(
            pool,
            &NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path("/tv/the-show/s01e01.mkv".to_owned())
                .size(1_000)
                .mtime(t)
                .season_id(Some(season.id.clone()))
                .episode_number(Some(1))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("seed episode");
        (show.id.to_string(), season.id.to_string(), episode.id)
    }

    #[tokio::test]
    async fn show_list_detail_and_episodes() {
        let pool = test_pool().await;
        let (show_id, season_id, episode_id) = seed_show(&pool).await;

        let state = crate::AppState::new(pool, None);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        // List shows.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/shows")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body.as_array().unwrap().len(), 1);
        assert_eq!(body[0]["title"], "The Show");
        assert_eq!(body[0]["episode_count"], 1);

        // Show detail with seasons.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/shows/{show_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["show"]["id"], show_id);
        assert_eq!(body["seasons"].as_array().unwrap().len(), 1);
        assert_eq!(body["seasons"][0]["season_number"], 1);

        // Show seasons listing.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/shows/{show_id}/seasons"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body.as_array().unwrap().len(), 1);

        // Show items (episodes) — enriched.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/shows/{show_id}/items"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["episode_number"], 1);

        // Season detail with parent show.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/seasons/{season_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["season"]["season_number"], 1);
        assert_eq!(body["show"]["title"], "The Show");

        // Season items.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/seasons/{season_id}/items"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["id"], episode_id.to_string());
    }

    #[tokio::test]
    async fn show_endpoints_return_404_for_nonexistent_ids() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        for path in [
            "/api/v1/shows/00000000-0000-4000-8000-000000000000",
            "/api/v1/shows/00000000-0000-4000-8000-000000000000/seasons",
            "/api/v1/shows/00000000-0000-4000-8000-000000000000/items",
            "/api/v1/seasons/00000000-0000-4000-8000-000000000000",
            "/api/v1/seasons/00000000-0000-4000-8000-000000000000/items",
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
}
