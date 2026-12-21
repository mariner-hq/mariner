//! Show & season endpoints — the show-centric TV browse path.
//!
//! Episodes are ordinary `media_items` with `season_id` set, paginated as
//! summary cards through the shared batch path.

use crate::error::ApiError;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::{
    EnrichmentAcceptedResponse, PaginatedItemsResponse, SeasonDetailResponse, SeasonResponse,
    ShowDetailResponse, ShowSummaryResponse,
};
use crate::routes::pagination::{PaginationParams, clamp_pagination};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use mariner_core::ModelError;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{EnrichmentService, ServiceError, ShowService};
use mariner_core::{LibraryId, SeasonId, ShowId};
use serde::Deserialize;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Query parameters for the shows listing.
#[derive(Debug, Deserialize)]
pub struct ShowsQuery {
    /// Restrict to shows belonging to this library.
    pub library_id: Option<String>,
    /// Maximum shows to return (1-100). Absent = every matching show.
    pub limit: Option<i64>,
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

/// List shows — optionally filtered to one library — ordered by title.
#[utoipa::path(
    get,
    path = "/api/v1/shows",
    params(
        ("library_id" = Option<String>, Query, description = "Restrict to shows in this library"),
        ("limit" = Option<i64>, Query, description = "Maximum shows to return (1-100). Absent = every matching show"),
    ),
    responses(
        (status = 200, description = "Show summary cards", body = Vec<ShowSummaryResponse>),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "shows"
)]
pub async fn list_shows(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Query(query): Query<ShowsQuery>,
) -> Result<Json<Vec<ShowSummaryResponse>>, ApiError> {
    let library_id = query
        .library_id
        .as_deref()
        .map(LibraryId::parse_str)
        .transpose()?;
    // An explicit library_id is grant-checked here; an unscoped listing is
    // limited to the viewer's granted libraries (None = admin).
    if let Some(lib_id) = &library_id
        && !state
            .library_service
            .can_access(auth.is_admin(), &auth.id(), lib_id)
            .await?
    {
        return Err(ApiError::Model(ModelError::LibraryNotFound(
            lib_id.to_string(),
        )));
    }
    let allowed = state
        .library_service
        .accessible_library_ids(auth.is_admin(), &auth.id())
        .await?;
    let shows = state
        .show_service
        .list_shows(
            library_id,
            query.limit.map(|l| l.clamp(1, 100)),
            allowed.as_deref(),
        )
        .await?;
    let translations = state.show_service.translations_for_shows(&shows).await?;
    let result = shows
        .iter()
        .map(|show| {
            ShowSummaryResponse::from_show(show).localized(
                translations.get(&show.id).unwrap_or(&Default::default()),
                &auth.ui_language,
            )
        })
        .collect();
    Ok(Json(result))
}

/// Get a show with its seasons.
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
    let detail = service
        .get_show(ShowId::parse_str(&id)?, Some((&auth.id(), auth.is_admin())))
        .await?;
    Ok(Json(ShowDetailResponse::from_detail_localized(
        &detail,
        &auth.ui_language,
    )))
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
    let detail = service
        .get_show(ShowId::parse_str(&id)?, Some((&auth.id(), auth.is_admin())))
        .await?;
    let result = detail
        .seasons
        .iter()
        .map(|season| {
            SeasonResponse::from_season(season).localized(
                detail
                    .season_translations
                    .get(&season.id)
                    .unwrap_or(&Default::default()),
                &auth.ui_language,
            )
        })
        .collect();
    Ok(Json(result))
}

/// List every episode of a show (across all seasons), paginated as summary
/// cards, ordered by season number then episode number.
#[utoipa::path(
    get,
    path = "/api/v1/shows/{id}/items",
    params(
        ("id" = String, Path, description = "Show id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated episode summaries with effective metadata", body = PaginatedItemsResponse),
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
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let result = service
        .list_show_items(
            ShowId::parse_str(&id)?,
            offset,
            limit,
            restriction.as_ref(),
            Some(auth.id()),
            auth.is_admin(),
        )
        .await?;
    Ok(Json(PaginatedItemsResponse::from_result_localized(
        result,
        &auth.ui_language,
    )))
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
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<SeasonDetailResponse>, ApiError> {
    let detail = service
        .get_season(
            SeasonId::parse_str(&id)?,
            Some((&auth.id(), auth.is_admin())),
        )
        .await?;
    Ok(Json(SeasonDetailResponse::from_season_detail_localized(
        &detail,
        &auth.ui_language,
    )))
}

/// List a season's episodes, paginated as summary cards, ordered by episode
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
        (status = 200, description = "Paginated episode summaries with effective metadata", body = PaginatedItemsResponse),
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
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let result = service
        .list_season_items(
            SeasonId::parse_str(&id)?,
            offset,
            limit,
            restriction.as_ref(),
            Some(auth.id()),
            auth.is_admin(),
        )
        .await?;
    Ok(Json(PaginatedItemsResponse::from_result_localized(
        result,
        &auth.ui_language,
    )))
}

/// Admin-triggered show enrichment — enqueues the show (and its seasons) plus
/// every episode still missing enrichment as a durable `enrich` job.
#[utoipa::path(
    post,
    path = "/api/v1/shows/{id}/enrich",
    params(("id" = String, Path, description = "Show id")),
    responses(
        (status = 202, description = "Enrichment job accepted", body = EnrichmentAcceptedResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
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
) -> Result<(StatusCode, Json<EnrichmentAcceptedResponse>), ApiError> {
    require_admin(&auth)?;
    let svc = service.ok_or_else(|| {
        ApiError::ServiceUnavailable("no metadata providers configured".to_owned())
    })?;
    let show_id = ShowId::parse_str(&id)?;
    let job_id = svc
        .enqueue_show_job(show_id, Some(auth.id()))
        .await
        .map_err(|e| ApiError::from(ServiceError::from(e)))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(EnrichmentAcceptedResponse {
            job_id: job_id.to_string(),
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::ItemId;
    use mariner_core::LibraryType;
    use mariner_core::NewTvSeason;
    use mariner_core::NewTvShow;
    use mariner_core::test_support::now_secs;
    use mariner_core::write_actor::WriteActorHandle;
    use mariner_core::{self, NewMediaItem};
    use mariner_core::{NewMediaItemCast, NewMediaItemCrew};
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    async fn seed_show(handle: &WriteActorHandle, _pool: &SqlitePool) -> (String, String, ItemId) {
        let t = now_secs();
        let lib = mariner_core::test_support::seed_library(handle, "TV", LibraryType::Tv, "").await;
        let show = mariner_core::test_support::insert_tv_show(
            handle,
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
        let season = mariner_core::test_support::insert_tv_season(
            handle,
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
        let episode = mariner_core::models::media_item::insert(
            handle,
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
        let (state, token, _db) = authenticated_test_state().await;
        let (show_id, season_id, episode_id) = seed_show(&_db.handle, &_db.pool).await;
        let app = router().with_state(state);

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
    async fn show_and_season_detail_roll_up_episode_cast_and_crew() {
        let (state, token, _db) = authenticated_test_state().await;
        let (show_id, season_id, episode_id) = seed_show(&_db.handle, &_db.pool).await;
        let app = router().with_state(state);
        let t = now_secs();

        let keanu = mariner_core::test_support::seed_person(&_db.handle, "Keanu Reeves").await;
        mariner_core::test_support::credit_as_cast(
            &_db.handle,
            &NewMediaItemCast {
                media_item_id: episode_id.clone(),
                person_id: keanu.id.clone(),
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit cast");
        mariner_core::test_support::credit_as_crew(
            &_db.handle,
            &NewMediaItemCrew {
                media_item_id: episode_id,
                person_id: keanu.id.clone(),
                job: "Director".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("credit crew");

        // Show detail carries the aggregated rollup (deduped by person).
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
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let cast = body["cast"].as_array().unwrap();
        assert_eq!(cast.len(), 1);
        assert_eq!(cast[0]["name"], "Keanu Reeves");
        assert_eq!(cast[0]["character_name"], "Neo");
        let crew = body["crew"].as_array().unwrap();
        assert_eq!(crew.len(), 1);
        assert_eq!(crew[0]["job"], "Director");

        // Season detail does the same, scoped to its episodes.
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
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["cast"].as_array().unwrap().len(), 1);
        assert_eq!(body["crew"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn season_detail_localizes_parent_show_title() {
        use mariner_core::write_actor::{SqlValue, TableName, WritePriority};

        let (state, token, db) = authenticated_test_state().await;
        let (show_id, season_id, _episode_id) = seed_show(&db.handle, &db.pool).await;
        let t = now_secs();
        db.handle
            .insert(
                WritePriority::Low,
                TableName::MetadataTranslations,
                vec![
                    "entity_type",
                    "entity_id",
                    "language",
                    "field",
                    "value",
                    "normalized_value",
                    "source",
                    "created_at",
                    "updated_at",
                ],
                vec![
                    SqlValue::text("show"),
                    SqlValue::text(show_id.clone()),
                    SqlValue::text("ar"),
                    SqlValue::text("title"),
                    SqlValue::text("العرض"),
                    SqlValue::text(mariner_core::normalize_name("العرض")),
                    SqlValue::text("tmdb"),
                    SqlValue::integer(t),
                    SqlValue::integer(t),
                ],
            )
            .await
            .expect("seed show translation");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/seasons/{season_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("accept-language", "ar")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["show"]["title"], "العرض");
    }

    #[tokio::test]
    async fn show_endpoints_return_404_for_nonexistent_ids() {
        let (state, token, _db) = authenticated_test_state().await;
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
