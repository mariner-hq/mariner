//! Smart playlist endpoints — CRUD for saved browse queries plus read-time
//! evaluation.
//!
//! The request body carries `rules` as raw JSON (a recursive `FilterNode`); the
//! handler decodes it to the typed tree and the service validates every clause
//! before anything is stored, so an unknown field/operator is a 422 at the
//! boundary. Evaluation runs through the shared browse engine, so a playlist
//! sees exactly what a live listing with the same filter would.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{PaginatedLibraryItemsResponse, SmartPlaylistResponse};
use crate::routes::pagination::{PaginationParams, clamp_pagination};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::SmartPlaylistId;
use mariner_core::{FilterNode, SortKey, parse_sort_key};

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
    /// Recursive filter tree (`{kind: "clause"|"group", …}`); `null`/omitted
    /// matches every entry the viewer can see.
    #[serde(default)]
    pub rules: Option<serde_json::Value>,
    /// Ordered sort tokens (`rating_desc`, `title_asc`, …), primary first.
    #[serde(default)]
    pub sorts: Vec<String>,
}

/// Decode the raw `rules` JSON into the typed filter tree.
fn parse_rules(value: Option<serde_json::Value>) -> Result<Option<FilterNode>, ApiError> {
    match value {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => serde_json::from_value(value)
            .map(Some)
            .map_err(|e| ApiError::UnprocessableEntity(format!("invalid rules: {e}"))),
    }
}

/// Decode the sort token list; an unknown token is a 422.
fn parse_sorts(tokens: &[String]) -> Result<Vec<SortKey>, ApiError> {
    tokens
        .iter()
        .map(|token| {
            parse_sort_key(token).ok_or_else(|| {
                ApiError::UnprocessableEntity(format!("invalid sort token: {token}"))
            })
        })
        .collect()
}

/// Create a smart playlist for the authenticated user.
#[utoipa::path(
    post,
    path = "/api/v1/smart-playlists",
    request_body = SmartPlaylistRequest,
    responses(
        (status = 201, description = "Playlist created", body = SmartPlaylistResponse),
        (status = 422, description = "Invalid name, rules, or sort", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "smart-playlists"
)]
pub async fn create_playlist(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Json(body): Json<SmartPlaylistRequest>,
) -> Result<(StatusCode, Json<SmartPlaylistResponse>), ApiError> {
    let filter = parse_rules(body.rules)?;
    let sorts = parse_sorts(&body.sorts)?;
    let viewer = auth.viewer(&state.library_service).await?;
    let playlist = state
        .smart_playlist_service
        .create(&viewer, &body.name, filter, &sorts)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(SmartPlaylistResponse::from_playlist(&playlist)),
    ))
}

/// List the authenticated user's playlists, newest first.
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
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<Vec<SmartPlaylistResponse>>, ApiError> {
    let viewer = auth.viewer(&state.library_service).await?;
    let playlists = state.smart_playlist_service.list(&viewer).await?;
    let result = playlists
        .iter()
        .map(SmartPlaylistResponse::from_playlist)
        .collect();
    Ok(Json(result))
}

/// Get a single smart playlist by id (owner or admin).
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
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<SmartPlaylistResponse>, ApiError> {
    let viewer = auth.viewer(&state.library_service).await?;
    let playlist = state
        .smart_playlist_service
        .get(SmartPlaylistId::parse_str(&id)?, &viewer)
        .await?;
    Ok(Json(SmartPlaylistResponse::from_playlist(&playlist)))
}

/// Fully replace a playlist's definition (name, filter tree, sort keys).
#[utoipa::path(
    put,
    path = "/api/v1/smart-playlists/{id}",
    params(("id" = String, Path, description = "Smart playlist id")),
    request_body = SmartPlaylistRequest,
    responses(
        (status = 200, description = "Playlist updated", body = SmartPlaylistResponse),
        (status = 404, description = "Playlist not found", body = ErrorBody),
        (status = 422, description = "Invalid name, rules, or sort", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "smart-playlists"
)]
pub async fn update_playlist(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<SmartPlaylistRequest>,
) -> Result<Json<SmartPlaylistResponse>, ApiError> {
    let filter = parse_rules(body.rules)?;
    let sorts = parse_sorts(&body.sorts)?;
    let viewer = auth.viewer(&state.library_service).await?;
    let playlist = state
        .smart_playlist_service
        .update(
            SmartPlaylistId::parse_str(&id)?,
            &viewer,
            &body.name,
            filter,
            &sorts,
        )
        .await?;
    Ok(Json(SmartPlaylistResponse::from_playlist(&playlist)))
}

/// Delete a smart playlist (owner or admin).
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
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let viewer = auth.viewer(&state.library_service).await?;
    state
        .smart_playlist_service
        .delete(SmartPlaylistId::parse_str(&id)?, &viewer)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Evaluate a smart playlist at read time through the shared browse engine:
/// run its saved filter against the current library state, paginated and fully
/// enriched. Every read re-runs the query — never materialized.
#[utoipa::path(
    get,
    path = "/api/v1/smart-playlists/{id}/items",
    params(
        ("id" = String, Path, description = "Smart playlist id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Structured library entries matching the playlist's filter — a TV hit carries its full seasons", body = PaginatedLibraryItemsResponse),
        (status = 404, description = "Playlist not found", body = ErrorBody),
        (status = 422, description = "Stored rules or sorts are corrupt", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "smart-playlists"
)]
pub async fn get_playlist_items(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedLibraryItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let viewer = auth.viewer(&state.library_service).await?;
    let result = state
        .smart_playlist_service
        .evaluate(SmartPlaylistId::parse_str(&id)?, offset, limit, &viewer)
        .await?;
    Ok(Json(PaginatedLibraryItemsResponse::from_result(result)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{authenticated_test_state, body_json};
    use axum::body::Body;
    use axum::http::Request;
    use mariner_core::LibraryType;
    use mariner_core::NewMediaMetadata;
    use mariner_core::test_support::{self, TestDb};
    use mariner_core::write_actor::WriteActorHandle;
    use tower::util::ServiceExt;

    async fn seed_library(handle: &WriteActorHandle, name: &str) -> mariner_core::Library {
        test_support::seed_library(handle, name, LibraryType::Movie, "").await
    }

    async fn seed_movie(
        db: &TestDb,
        library_id: &mariner_core::LibraryId,
        path: &str,
        title: &str,
        year: i64,
    ) -> mariner_core::ItemId {
        let item = test_support::seed_media_item(&db.handle, library_id, path).await;
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title(title.to_owned())
                .year(Some(year))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid metadata"),
        )
        .await
        .expect("insert metadata");
        item.id
    }

    fn post(uri: &str, token: &str, body: serde_json::Value) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json")
            .header("cookie", format!("mariner_session={token}"))
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    fn get(uri: &str, token: &str) -> Request<Body> {
        Request::builder()
            .method("GET")
            .uri(uri)
            .header("cookie", format!("mariner_session={token}"))
            .body(Body::empty())
            .unwrap()
    }

    #[tokio::test]
    async fn create_list_get_update_delete_round_trip() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let rules = serde_json::json!({
            "kind": "clause",
            "field": "year",
            "operator": "gte",
            "value": { "type": "number", "value": 2000 }
        });
        let res = app
            .clone()
            .oneshot(post(
                "/api/v1/smart-playlists",
                &token,
                serde_json::json!({ "name": "Modern", "rules": rules, "sorts": ["rating_desc"] }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let body = body_json(res).await;
        let id = body["id"].as_str().unwrap().to_owned();
        assert_eq!(body["rules"]["field"], "year");
        assert_eq!(body["sorts"], "rating_desc");

        let res = app
            .clone()
            .oneshot(get("/api/v1/smart-playlists", &token))
            .await
            .unwrap();
        assert_eq!(body_json(res).await.as_array().unwrap().len(), 1);

        let res = app
            .clone()
            .oneshot(get(&format!("/api/v1/smart-playlists/{id}"), &token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/smart-playlists/{id}"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(
                        serde_json::json!({ "name": "Renamed", "rules": null, "sorts": [] })
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["name"], "Renamed");
        assert_eq!(body["rules"], serde_json::Value::Null);
        assert_eq!(body["sorts"], serde_json::Value::Null);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/smart-playlists/{id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn update_round_trips_a_filter_and_sort_list() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(post(
                "/api/v1/smart-playlists",
                &token,
                serde_json::json!({ "name": "Everything", "rules": null, "sorts": [] }),
            ))
            .await
            .unwrap();
        let created = body_json(res).await;
        let id = created["id"].as_str().unwrap().to_owned();
        assert_eq!(created["rules"], serde_json::Value::Null);
        assert_eq!(created["sorts"], serde_json::Value::Null);

        let rules = serde_json::json!({
            "kind": "clause",
            "field": "year",
            "operator": "lte",
            "value": { "type": "number", "value": 2010 }
        });
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/smart-playlists/{id}"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(
                        serde_json::json!({
                            "name": "Older",
                            "rules": rules,
                            "sorts": ["year_desc", "title_asc"],
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let updated = body_json(res).await;
        assert_eq!(updated["rules"], rules);
        assert_eq!(updated["sorts"], "year_desc,title_asc");

        let res = app
            .oneshot(get(&format!("/api/v1/smart-playlists/{id}"), &token))
            .await
            .unwrap();
        let fetched = body_json(res).await;
        assert_eq!(fetched["rules"], rules);
        assert_eq!(fetched["sorts"], "year_desc,title_asc");
    }

    #[tokio::test]
    async fn evaluate_runs_the_saved_filter_through_the_browse_engine() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies").await;
        seed_movie(&db, &lib.id, "/movies/old.mkv", "Old", 1980).await;
        seed_movie(&db, &lib.id, "/movies/new.mkv", "New", 2020).await;
        let app = router().with_state(state);

        let rules = serde_json::json!({
            "kind": "group",
            "conjunction": "and",
            "children": [{
                "kind": "clause",
                "field": "year",
                "operator": "gte",
                "value": { "type": "number", "value": 2000 }
            }]
        });
        let res = app
            .clone()
            .oneshot(post(
                "/api/v1/smart-playlists",
                &token,
                serde_json::json!({ "name": "Modern", "rules": rules, "sorts": ["title_asc"] }),
            ))
            .await
            .unwrap();
        let id = body_json(res).await["id"].as_str().unwrap().to_owned();

        let res = app
            .oneshot(get(&format!("/api/v1/smart-playlists/{id}/items"), &token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["item"]["title"], "New");
    }

    #[tokio::test]
    async fn evaluate_supports_added_within_days_and_watched() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies").await;
        seed_movie(&db, &lib.id, "/movies/fresh.mkv", "Fresh", 2020).await;
        let app = router().with_state(state);

        // Added within the last day matches the just-scanned item; watched=false
        // matches it too (nothing has played).
        let rules = serde_json::json!({
            "kind": "group",
            "conjunction": "and",
            "children": [
                { "kind": "clause", "field": "added_within_days", "operator": "eq", "value": { "type": "number", "value": 1 } },
                { "kind": "clause", "field": "watched", "operator": "eq", "value": { "type": "bool", "value": false } }
            ]
        });
        let res = app
            .clone()
            .oneshot(post(
                "/api/v1/smart-playlists",
                &token,
                serde_json::json!({ "name": "Fresh unwatched", "rules": rules, "sorts": [] }),
            ))
            .await
            .unwrap();
        let id = body_json(res).await["id"].as_str().unwrap().to_owned();

        let res = app
            .oneshot(get(&format!("/api/v1/smart-playlists/{id}/items"), &token))
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["item"]["title"], "Fresh");
    }

    #[tokio::test]
    async fn create_rejects_unknown_rule_operator() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let rules = serde_json::json!({
            "kind": "clause",
            "field": "year",
            "operator": "sideways",
            "value": { "type": "number", "value": 2000 }
        });
        let res = app
            .oneshot(post(
                "/api/v1/smart-playlists",
                &token,
                serde_json::json!({ "name": "Bad", "rules": rules, "sorts": [] }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn create_rejects_an_unknown_sort_token() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(post(
                "/api/v1/smart-playlists",
                &token,
                serde_json::json!({ "name": "Bad sort", "rules": null, "sorts": ["nonsense_desc"] }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn playlists_are_private_to_their_owner() {
        let db = test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let owner = state
            .user_service
            .create_user("owner", "password", None, false)
            .await
            .expect("owner");
        let other = state
            .user_service
            .create_user("other", "password", None, false)
            .await
            .expect("other");
        let owner_token = state
            .auth_service
            .create_session(owner.id)
            .await
            .expect("owner session");
        let other_token = state
            .auth_service
            .create_session(other.id)
            .await
            .expect("other session");
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(post(
                "/api/v1/smart-playlists",
                &owner_token,
                serde_json::json!({ "name": "Private", "rules": null, "sorts": [] }),
            ))
            .await
            .unwrap();
        let id = body_json(res).await["id"].as_str().unwrap().to_owned();

        // Another user sees the same 404 as a missing playlist — no existence leak.
        for uri in [
            format!("/api/v1/smart-playlists/{id}"),
            format!("/api/v1/smart-playlists/{id}/items"),
        ] {
            let res = app.clone().oneshot(get(&uri, &other_token)).await.unwrap();
            assert_eq!(
                res.status(),
                StatusCode::NOT_FOUND,
                "expected 404 for {uri}"
            );
        }
    }
}
