//! Collection endpoints — CRUD for user-owned collections plus item
//! membership management.
//!
//! A collection is private to the authenticated account (admins may manage
//! any); the service resolves and enforces ownership.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{CollectionResponse, PaginatedLibraryItemsResponse};
use crate::routes::pagination::{PaginationParams, clamp_pagination};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Json, Router};
use mariner_core::services::CollectionService;
use mariner_core::services::collection::CollectionMembershipTarget;
use mariner_core::{CollectionId, ItemId, ShowId};
use serde::Deserialize;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Request body for creating (POST) or renaming (PUT) a collection.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CollectionRequest {
    /// Collection name (must not be empty).
    pub name: String,
}

/// Request body for adding an item or TV show to a collection (POST.../items).
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct AddCollectionItemRequest {
    /// Media item to add — exactly one of `media_item_id` / `show_id`.
    pub media_item_id: Option<String>,
    /// TV show to add — exactly one of `media_item_id` / `show_id`.
    pub show_id: Option<String>,
}

/// Routes for the collections resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/collections",
            get(list_collections).post(create_collection),
        )
        .route(
            "/api/v1/collections/:id",
            get(get_collection)
                .put(update_collection)
                .delete(delete_collection),
        )
        .route(
            "/api/v1/collections/:id/items",
            get(get_collection_items).post(add_collection_item),
        )
        .route(
            "/api/v1/collections/:id/items/:itemId",
            delete(remove_collection_item),
        )
}

/// Query params for the collections list — an optional membership probe used
/// by the add-to-collection picker.
#[derive(Debug, Deserialize)]
pub struct ListCollectionsParams {
    /// When given, each response reports whether this media item is a member.
    pub contains_item_id: Option<String>,
    /// When given, each response reports whether this TV show is a member.
    pub contains_show_id: Option<String>,
}

/// List the authenticated viewer's collections, each with its member count. The
/// `contains_*` params turn the response into a membership probe for the
/// add-to-collection picker (exactly one may be given).
#[utoipa::path(
    get,
    path = "/api/v1/collections",
    params(
        ("contains_item_id" = Option<String>, Query, description = "Report whether each collection contains this media item"),
        ("contains_show_id" = Option<String>, Query, description = "Report whether each collection contains this TV show"),
    ),
    responses(
        (status = 200, description = "List of collections with item counts", body = Vec<CollectionResponse>),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "collections"
)]
pub async fn list_collections(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Query(params): Query<ListCollectionsParams>,
) -> Result<Json<Vec<CollectionResponse>>, ApiError> {
    let contains = match (params.contains_item_id, params.contains_show_id) {
        (Some(item_id), None) => Some(CollectionMembershipTarget::Item(ItemId::parse_str(
            &item_id,
        )?)),
        (None, Some(show_id)) => Some(CollectionMembershipTarget::Show(ShowId::parse_str(
            &show_id,
        )?)),
        (Some(_), Some(_)) => {
            return Err(ApiError::UnprocessableEntity(
                "only one of contains_item_id or contains_show_id may be given".into(),
            ));
        }
        (None, None) => None,
    };
    let viewer = auth.viewer(&state.library_service).await?;
    let collections = state.collection_service.list(&viewer, contains).await?;
    let result = collections
        .iter()
        .map(CollectionResponse::from_collection_with_count)
        .collect();
    Ok(Json(result))
}

/// Create a collection for the authenticated viewer.
#[utoipa::path(
    post,
    path = "/api/v1/collections",
    request_body = CollectionRequest,
    responses(
        (status = 201, description = "Collection created", body = CollectionResponse),
        (status = 422, description = "Empty name", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "collections"
)]
pub async fn create_collection(
    State(service): State<CollectionService>,
    auth: AuthUser,
    Json(body): Json<CollectionRequest>,
) -> Result<(StatusCode, Json<CollectionResponse>), ApiError> {
    let collection = service.create(auth.id(), &body.name).await?;
    let item_count = 0;
    Ok((
        StatusCode::CREATED,
        Json(CollectionResponse::from_collection(&collection, item_count)),
    ))
}

/// Get a single collection with its item count.
#[utoipa::path(
    get,
    path = "/api/v1/collections/{id}",
    params(("id" = String, Path, description = "Collection id")),
    responses(
        (status = 200, description = "Collection details", body = CollectionResponse),
        (status = 404, description = "Collection not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "collections"
)]
pub async fn get_collection(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<CollectionResponse>, ApiError> {
    let viewer = auth.viewer(&state.library_service).await?;
    let collection = state
        .collection_service
        .get(CollectionId::parse_str(&id)?, &viewer)
        .await?;
    Ok(Json(CollectionResponse::from_collection(
        &collection.collection,
        collection.item_count,
    )))
}

/// Rename a collection.
#[utoipa::path(
    put,
    path = "/api/v1/collections/{id}",
    params(("id" = String, Path, description = "Collection id")),
    request_body = CollectionRequest,
    responses(
        (status = 200, description = "Collection renamed", body = CollectionResponse),
        (status = 404, description = "Collection not found", body = ErrorBody),
        (status = 422, description = "Empty name", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "collections"
)]
pub async fn update_collection(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<CollectionRequest>,
) -> Result<Json<CollectionResponse>, ApiError> {
    let viewer = auth.viewer(&state.library_service).await?;
    let collection = state
        .collection_service
        .update_name(CollectionId::parse_str(&id)?, &body.name, &viewer)
        .await?;
    Ok(Json(CollectionResponse::from_collection(
        &collection.collection,
        collection.item_count,
    )))
}

/// Delete a collection. A missing collection — or one owned by another
/// account — is a 404.
#[utoipa::path(
    delete,
    path = "/api/v1/collections/{id}",
    params(("id" = String, Path, description = "Collection id")),
    responses(
        (status = 204, description = "Collection deleted"),
        (status = 404, description = "Collection not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "collections"
)]
pub async fn delete_collection(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let viewer = auth.viewer(&state.library_service).await?;
    state
        .collection_service
        .delete(CollectionId::parse_str(&id)?, &viewer)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// List a collection's members as a mixed items+shows union, paginated and
/// fully enriched — episodes never surface (they collapse into their show),
/// matching search/genre/person.
#[utoipa::path(
    get,
    path = "/api/v1/collections/{id}/items",
    params(
        ("id" = String, Path, description = "Collection id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Structured library entries in the collection", body = PaginatedLibraryItemsResponse),
        (status = 404, description = "Collection not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "collections"
)]
pub async fn get_collection_items(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedLibraryItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let viewer = auth.viewer(&state.library_service).await?;
    let result = state
        .collection_service
        .list_items(CollectionId::parse_str(&id)?, offset, limit, &viewer)
        .await?;
    Ok(Json(PaginatedLibraryItemsResponse::from_result(result)))
}

/// Add a media item or TV show to a collection. Duplicate adds are a no-op
/// success; exactly one of `media_item_id` / `show_id` is required.
#[utoipa::path(
    post,
    path = "/api/v1/collections/{id}/items",
    params(("id" = String, Path, description = "Collection id")),
    request_body = AddCollectionItemRequest,
    responses(
        (status = 204, description = "Item or show added (or already present)"),
        (status = 404, description = "Collection, media item, or show not found", body = ErrorBody),
        (status = 422, description = "Neither or both target ids given", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "collections"
)]
pub async fn add_collection_item(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<AddCollectionItemRequest>,
) -> Result<StatusCode, ApiError> {
    let media_item_id = body
        .media_item_id
        .as_deref()
        .map(ItemId::parse_str)
        .transpose()?;
    let show_id = body.show_id.as_deref().map(ShowId::parse_str).transpose()?;
    if media_item_id.is_none() && show_id.is_none() {
        return Err(ApiError::UnprocessableEntity(
            "exactly one of media_item_id or show_id is required".into(),
        ));
    }
    let viewer = auth.viewer(&state.library_service).await?;
    state
        .collection_service
        .add_item(
            CollectionId::parse_str(&id)?,
            media_item_id,
            show_id,
            &viewer,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Remove a media item or TV show from a collection. Idempotent.
#[utoipa::path(
    delete,
    path = "/api/v1/collections/{id}/items/{itemId}",
    params(
        ("id" = String, Path, description = "Collection id"),
        ("itemId" = String, Path, description = "Media item or TV show id"),
    ),
    responses(
        (status = 204, description = "Member removed"),
        (status = 404, description = "Collection not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "collections"
)]
pub async fn remove_collection_item(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path((id, item_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    // The `{itemId}` path slot serves both membership kinds (both are UUIDs) —
    // the service tries the item membership first, then the show membership.
    let viewer = auth.viewer(&state.library_service).await?;
    state
        .collection_service
        .remove_membership(
            CollectionId::parse_str(&id)?,
            Some(ItemId::parse_str(&item_id)?),
            Some(ShowId::parse_str(&item_id)?),
            &viewer,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::LibraryType;
    use mariner_core::write_actor::WriteActorHandle;
    use tower::util::ServiceExt;

    async fn seed_item(handle: &WriteActorHandle, name: &str) -> ItemId {
        let lib = mariner_core::test_support::seed_library(
            handle,
            &format!("test_lib_{name}"),
            LibraryType::Movie,
            "",
        )
        .await;
        let item = mariner_core::test_support::seed_media_item(
            handle,
            &lib.id,
            &format!("/movies/{name}.mkv"),
        )
        .await;
        let t = mariner_core::test_support::now_secs();
        mariner_core::test_support::insert_media_metadata(
            handle,
            &mariner_core::NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title(name.to_owned())
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid metadata"),
        )
        .await
        .expect("insert metadata");
        item.id
    }

    #[tokio::test]
    async fn create_and_list_collection() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/collections")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"name":"Favorites 2026"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let body = body_json(res).await;
        assert_eq!(body["name"], "Favorites 2026");
        assert_eq!(body["item_count"], 0);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/collections")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body.as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn create_collection_rejects_empty_name() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/collections")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"name":"  "}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn get_collection_returns_404_for_nonexistent_id() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/collections/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn add_item_then_list_items() {
        let (state, token, _db) = authenticated_test_state().await;

        let item_id = seed_item(&_db.handle, "example_title").await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/collections")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"name":"Marathon"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let collection = body_json(res).await;
        let collection_id = collection["id"].as_str().unwrap().to_owned();

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/collections/{collection_id}/items"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(format!(r#"{{"media_item_id":"{}"}}"#, item_id)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        // Duplicate add is a no-op.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/collections/{collection_id}/items"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(format!(r#"{{"media_item_id":"{}"}}"#, item_id)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/collections/{collection_id}/items"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["item"]["path"], "/movies/example_title.mkv");

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/collections/{collection_id}"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"name":"Renamed"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["name"], "Renamed");

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!(
                        "/api/v1/collections/{collection_id}/items/{}",
                        item_id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/collections/{collection_id}/items"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["total"], 0);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/collections/{collection_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn add_item_returns_404_for_nonexistent_item() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/collections")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"name":"Empty"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let collection_id = body_json(res).await["id"].as_str().unwrap().to_owned();

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/collections/{collection_id}/items"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(
                        r#"{"media_item_id":"00000000-0000-4000-8000-000000000000"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    /// A collection belongs to one account: every by-id route answers a
    /// foreign id with the same 404 as a missing one — no existence leak and
    /// no cross-user read, rename, delete, or membership change.
    #[tokio::test]
    async fn collections_are_private_to_their_owner() {
        let (state, owner_token, db) = authenticated_test_state().await;
        let other = state
            .user_service
            .create_user("other", "password", None, false)
            .await
            .expect("other user");
        let other_token = state
            .auth_service
            .create_session(other.id)
            .await
            .expect("other session");
        let item_id = seed_item(&db.handle, "private").await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/collections")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={owner_token}"))
                    .body(Body::from(r#"{"name":"Private"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let collection_id = body_json(res).await["id"].as_str().unwrap().to_owned();

        // The owner can populate it; the other account cannot touch any of it.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/collections/{collection_id}/items"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={owner_token}"))
                    .body(Body::from(format!(r#"{{"media_item_id":"{item_id}"}}"#)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let foreign_requests = [
            Request::builder()
                .uri(format!("/api/v1/collections/{collection_id}"))
                .header("cookie", format!("mariner_session={other_token}"))
                .body(Body::empty())
                .unwrap(),
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/collections/{collection_id}"))
                .header("content-type", "application/json")
                .header("cookie", format!("mariner_session={other_token}"))
                .body(Body::from(r#"{"name":"Stolen"}"#))
                .unwrap(),
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/collections/{collection_id}"))
                .header("cookie", format!("mariner_session={other_token}"))
                .body(Body::empty())
                .unwrap(),
            Request::builder()
                .uri(format!("/api/v1/collections/{collection_id}/items"))
                .header("cookie", format!("mariner_session={other_token}"))
                .body(Body::empty())
                .unwrap(),
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/collections/{collection_id}/items"))
                .header("content-type", "application/json")
                .header("cookie", format!("mariner_session={other_token}"))
                .body(Body::from(format!(r#"{{"media_item_id":"{item_id}"}}"#)))
                .unwrap(),
            Request::builder()
                .method("DELETE")
                .uri(format!(
                    "/api/v1/collections/{collection_id}/items/{item_id}"
                ))
                .header("cookie", format!("mariner_session={other_token}"))
                .body(Body::empty())
                .unwrap(),
        ];
        for request in foreign_requests {
            let uri = request.uri().to_string();
            let method = request.method().clone();
            let res = app.clone().oneshot(request).await.unwrap();
            assert_eq!(
                res.status(),
                StatusCode::NOT_FOUND,
                "expected 404 for {method} {uri}"
            );
        }

        // Untouched by the foreign attempts.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/collections/{collection_id}/items"))
                    .header("cookie", format!("mariner_session={owner_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
    }
}
