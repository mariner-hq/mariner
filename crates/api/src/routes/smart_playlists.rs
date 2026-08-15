//! Smart playlist endpoints — CRUD for rule-based playlists plus
//! read-time evaluation.
//!
//! The request body carries `rules` as raw JSON (`[{field, operator, value},
//! ...]`); the handler converts it to the typed rule list so unknown fields
//! and operators are rejected here with a 422 before the service (or DB) ever
//! sees them. Rule *semantics* (value normalization, positivity, library-type
//! validity) are enforced by the service.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{PaginatedMixedItemsResponse, SmartPlaylistResponse};
use crate::routes::pagination::{clamp_pagination, PaginationParams};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::domain::SmartPlaylistId;
use mariner_core::models::{SmartPlaylistRule, SmartPlaylistSort};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::SmartPlaylistService;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the smart-playlists resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/smart-playlists",
            get(list_playlists).post(create_playlist),
        )
        .route(
            "/api/v1/smart-playlists/:id",
            get(get_playlist)
                .put(update_playlist)
                .delete(delete_playlist),
        )
        .route("/api/v1/smart-playlists/:id/items", get(get_playlist_items))
}

/// Request body for creating (POST) or fully replacing (PUT) a playlist.
#[derive(Debug, serde::Deserialize, utoipa::ToSchema)]
pub struct SmartPlaylistRequest {
    /// Playlist name (must not be empty).
    pub name: String,
    /// Rule clauses: a flat array of `{field, operator, value}` objects,
    /// combined with implicit AND. An empty array matches every item.
    pub rules: serde_json::Value,
    /// Result-level ordering; omitted/`null` means `added_desc`.
    pub sort_order: Option<String>,
}

/// Parse the raw `rules` JSON into typed rules. Unknown rule fields and
/// operators fail here — the create-time rejection the acceptance criteria
/// require.
fn parse_rules(value: serde_json::Value) -> Result<Vec<SmartPlaylistRule>, ApiError> {
    serde_json::from_value(value)
        .map_err(|e| ApiError::UnprocessableEntity(format!("invalid rules: {e}")))
}

/// Parse the raw `sort_order` string into its enum form.
fn parse_sort(value: Option<String>) -> Result<Option<SmartPlaylistSort>, ApiError> {
    match value {
        None => Ok(None),
        Some(s) => SmartPlaylistSort::from_stored_str(&s)
            .map(Some)
            .ok_or_else(|| {
                ApiError::UnprocessableEntity(format!(
                    "invalid sort_order: {s} (expected added_desc, added_asc, rating_desc, \
                 rating_asc, year_desc, year_asc, or title_asc)"
                ))
            }),
    }
}

/// Create a smart playlist for the default owner.
#[utoipa::path(
    post,
    path = "/api/v1/smart-playlists",
    request_body = SmartPlaylistRequest,
    responses(
        (status = 201, description = "Playlist created", body = SmartPlaylistResponse),
        (status = 422, description = "Invalid name, rules, or sort order", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "smart-playlists"
)]
pub async fn create_playlist(
    State(service): State<SmartPlaylistService>,
    auth: AuthUser,
    Json(body): Json<SmartPlaylistRequest>,
) -> Result<(StatusCode, Json<SmartPlaylistResponse>), ApiError> {
    let rules = parse_rules(body.rules)?;
    let sort = parse_sort(body.sort_order)?;
    let playlist = service.create(auth.id(), &body.name, rules, sort).await?;
    Ok((
        StatusCode::CREATED,
        Json(SmartPlaylistResponse::from_playlist(&playlist)),
    ))
}

/// List the default owner's playlists, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/smart-playlists",
    responses(
        (status = 200, description = "List of playlists", body = Vec<SmartPlaylistResponse>),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "smart-playlists"
)]
pub async fn list_playlists(
    State(service): State<SmartPlaylistService>,
    auth: AuthUser,
) -> Result<Json<Vec<SmartPlaylistResponse>>, ApiError> {
    let playlists = service.list(auth.id()).await?;
    let result = playlists
        .iter()
        .map(SmartPlaylistResponse::from_playlist)
        .collect();
    Ok(Json(result))
}

/// Get a single smart playlist by id.
#[utoipa::path(
    get,
    path = "/api/v1/smart-playlists/{id}",
    params(("id" = String, Path, description = "Smart playlist id")),
    responses(
        (status = 200, description = "Playlist details", body = SmartPlaylistResponse),
        (status = 404, description = "Playlist not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "smart-playlists"
)]
pub async fn get_playlist(
    State(service): State<SmartPlaylistService>,
    _auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<SmartPlaylistResponse>, ApiError> {
    let playlist = service.get(SmartPlaylistId::parse_str(&id)?).await?;
    Ok(Json(SmartPlaylistResponse::from_playlist(&playlist)))
}

/// Fully replace a playlist's definition (name, rules, sort order).
#[utoipa::path(
    put,
    path = "/api/v1/smart-playlists/{id}",
    params(("id" = String, Path, description = "Smart playlist id")),
    request_body = SmartPlaylistRequest,
    responses(
        (status = 200, description = "Playlist updated", body = SmartPlaylistResponse),
        (status = 404, description = "Playlist not found", body = ErrorBody),
        (status = 422, description = "Invalid name, rules, or sort order", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "smart-playlists"
)]
pub async fn update_playlist(
    State(service): State<SmartPlaylistService>,
    _auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<SmartPlaylistRequest>,
) -> Result<Json<SmartPlaylistResponse>, ApiError> {
    let rules = parse_rules(body.rules)?;
    let sort = parse_sort(body.sort_order)?;
    let playlist = service
        .update(SmartPlaylistId::parse_str(&id)?, &body.name, rules, sort)
        .await?;
    Ok(Json(SmartPlaylistResponse::from_playlist(&playlist)))
}

/// Delete a smart playlist.
#[utoipa::path(
    delete,
    path = "/api/v1/smart-playlists/{id}",
    params(("id" = String, Path, description = "Smart playlist id")),
    responses(
        (status = 204, description = "Playlist deleted"),
        (status = 404, description = "Playlist not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "smart-playlists"
)]
pub async fn delete_playlist(
    State(service): State<SmartPlaylistService>,
    _auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service.delete(SmartPlaylistId::parse_str(&id)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Evaluate a smart playlist at read time: run its saved rules against the
/// current library state, paginated and fully enriched (effective metadata,
/// genres, cast, crew). Every read re-runs the query — never materialized.
#[utoipa::path(
    get,
    path = "/api/v1/smart-playlists/{id}/items",
    params(
        ("id" = String, Path, description = "Smart playlist id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated items and shows matching the playlist's rules — episodes collapse into their show", body = PaginatedMixedItemsResponse),
        (status = 404, description = "Playlist not found", body = ErrorBody),
        (status = 422, description = "Stored rules are corrupt", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "smart-playlists"
)]
pub async fn get_playlist_items(
    State(service): State<SmartPlaylistService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedMixedItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let result = service
        .evaluate(
            SmartPlaylistId::parse_str(&id)?,
            offset,
            limit,
            restriction.as_ref(),
            Some(auth.id()),
        )
        .await?;
    Ok(Json(PaginatedMixedItemsResponse::from_result(result)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::domain::{ItemId, LibraryId, UserId};
    use mariner_core::models::library::{Library, LibraryType};
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::media_metadata::NewMediaMetadata;
    use mariner_core::models::{SmartPlaylistRule, SmartPlaylistSort};
    use mariner_core::test_support::now_secs;
    use mariner_core::write_actor::WriteActorHandle;
    use tower::util::ServiceExt;

    /// The id of the user authenticated by `token` — direct service calls in
    /// tests bypass the router, so they need the user explicitly.
    async fn session_user_id(state: &crate::AppState, token: &str) -> UserId {
        state
            .auth_service
            .validate_session(token)
            .await
            .expect("valid session")
            .user
            .id
    }

    async fn seed_library(handle: &WriteActorHandle, name: &str, type_: LibraryType) -> Library {
        mariner_core::test_support::seed_library(handle, name, type_, "").await
    }

    async fn seed_item(
        handle: &WriteActorHandle,
        library_id: LibraryId,
        path: &str,
    ) -> mariner_core::models::MediaItem {
        let t = now_secs();
        media_item::insert(
            handle,
            &NewMediaItem::builder()
                .library_id(library_id)
                .path(path.to_owned())
                .size(1024)
                .mtime(t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("seed item")
    }

    async fn seed_metadata(
        handle: &WriteActorHandle,
        item_id: ItemId,
        title: &str,
        year: Option<i64>,
    ) {
        let t = now_secs();
        mariner_core::test_support::insert_media_metadata(
            handle,
            &NewMediaMetadata::builder()
                .media_item_id(item_id)
                .title(title.to_owned())
                .year(year)
                .runtime(Some(120))
                .overview(Some("Test overview".to_owned()))
                .poster_url(None)
                .provider_id(None)
                .provider(None)
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .content_rating(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed metadata");
    }

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn post_json(token: &str, body: serde_json::Value) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri("/api/v1/smart-playlists")
            .header("content-type", "application/json")
            .header("cookie", format!("mariner_session={token}"))
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn create_playlist_returns_201_with_echoed_rules() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let body = serde_json::json!({
            "name": "Unwatched 2000s",
            "rules": [
                {"field": "year", "operator": "gte", "value": 2000},
                {"field": "watched", "value": false}
            ],
            "sort_order": "rating_desc"
        });
        let res = app.clone().oneshot(post_json(&token, body)).await.unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);

        let json = body_json(res).await;
        assert_eq!(json["name"], "Unwatched 2000s");
        assert_eq!(json["sort_order"], "rating_desc");
        assert_eq!(json["rules"][0]["field"], "year");
        assert_eq!(json["rules"][1]["field"], "watched");
        assert!(json["id"].is_string());
    }

    #[tokio::test]
    async fn create_playlist_rejects_unknown_rule_field_with_422() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let body = serde_json::json!({
            "name": "Bad rules",
            "rules": [{"field": "nonexistent", "value": 1}]
        });
        let res = app.clone().oneshot(post_json(&token, body)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn create_playlist_rejects_bad_sort_order_with_422() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let body = serde_json::json!({
            "name": "Bad sort",
            "rules": [],
            "sort_order": "sideways"
        });
        let res = app.clone().oneshot(post_json(&token, body)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn list_playlists_returns_created_playlists() {
        let (state, token, _db) = authenticated_test_state().await;
        let user_id = session_user_id(&state, &token).await;
        state
            .smart_playlist_service
            .create(
                user_id.clone(),
                "One",
                vec![SmartPlaylistRule::Watched { value: false }],
                None,
            )
            .await
            .expect("create one");
        state
            .smart_playlist_service
            .create(user_id, "Two", vec![], Some(SmartPlaylistSort::RatingDesc))
            .await
            .expect("create two");

        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/smart-playlists")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let json = body_json(res).await;
        let mut names: Vec<_> = json
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec!["One", "Two"],
            "both created playlists are listed"
        );
    }

    #[tokio::test]
    async fn get_playlist_returns_playlist_and_404_when_missing() {
        let (state, token, _db) = authenticated_test_state().await;
        let user_id = session_user_id(&state, &token).await;
        let created = state
            .smart_playlist_service
            .create(user_id, "Solo", vec![], None)
            .await
            .expect("create");

        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/smart-playlists/{}", created.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let json = body_json(res).await;
        assert_eq!(json["name"], "Solo");

        let missing = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/smart-playlists/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn update_playlist_replaces_definition() {
        let (state, token, _db) = authenticated_test_state().await;
        let user_id = session_user_id(&state, &token).await;
        let created = state
            .smart_playlist_service
            .create(
                user_id,
                "Before",
                vec![SmartPlaylistRule::Watched { value: false }],
                None,
            )
            .await
            .expect("create");

        let app = router().with_state(state);

        let body = serde_json::json!({
            "name": "After",
            "rules": [{"field": "library_type", "operator": "eq", "value": "movie"}],
            "sort_order": "year_desc"
        });
        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/smart-playlists/{}", created.id))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let json = body_json(res).await;
        assert_eq!(json["name"], "After");
        assert_eq!(json["sort_order"], "year_desc");
        assert_eq!(json["rules"][0]["field"], "library_type");
    }

    #[tokio::test]
    async fn delete_playlist_returns_204_then_404() {
        let (state, token, _db) = authenticated_test_state().await;
        let user_id = session_user_id(&state, &token).await;
        let created = state
            .smart_playlist_service
            .create(user_id, "Doomed", vec![], None)
            .await
            .expect("create");

        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/smart-playlists/{}", created.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let missing = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/smart-playlists/{}", created.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn playlist_items_returns_matching_enriched_items() {
        let (state, token, _db) = authenticated_test_state().await;
        let user_id = session_user_id(&state, &token).await;
        let lib = seed_library(&_db.handle, "Movies", LibraryType::Movie).await;
        let die_hard = seed_item(&_db.handle, lib.id.clone(), "/movies/die-hard.mkv").await;
        seed_metadata(&_db.handle, die_hard.id, "Die Hard", Some(1988)).await;
        let gladiator = seed_item(&_db.handle, lib.id, "/movies/gladiator.mkv").await;
        seed_metadata(&_db.handle, gladiator.id, "Gladiator", Some(2000)).await;

        let playlist = state
            .smart_playlist_service
            .create(
                user_id,
                "2000s",
                vec![SmartPlaylistRule::Year {
                    operator: mariner_core::models::ComparisonOperator::Gte,
                    value: 2000,
                }],
                None,
            )
            .await
            .expect("create playlist");

        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/smart-playlists/{}/items", playlist.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let json = body_json(res).await;
        assert_eq!(json["total"], 1);
        assert_eq!(json["items"][0]["title"], "Gladiator");
        assert_eq!(json["items"][0]["year"], 2000);
    }

    #[tokio::test]
    async fn playlist_items_returns_404_for_missing_playlist() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/smart-playlists/00000000-0000-4000-8000-000000000000/items")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}
