//! Collection endpoints — CRUD for user-owned collections plus item
//! membership management.
//!
//! Collections attach to the single default owner; the service resolves
//! ownership.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{CollectionResponse, PaginatedMixedItemsResponse};
use crate::routes::pagination::{clamp_pagination, PaginationParams};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use mariner_core::domain::{CollectionId, ItemId, ShowId};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::collection::CollectionMembershipTarget;
use mariner_core::services::CollectionService;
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

/// Request body for adding an item or TV show to a collection (POST .../items).
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct AddCollectionItemRequest {
    /// Media item to add — exactly one of `media_item_id` / `show_id`.
    pub media_item_id: Option<String>,
    /// TV show to add — exactly one of `media_item_id` / `show_id`.
    pub show_id: Option<String>,
    /// Optional explicit position; defaults to appending at the end.
    pub position: Option<i64>,
}

/// One entry of a reorder request: the item and its new position.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ReorderEntry {
    pub media_item_id: String,
    pub position: i64,
}

/// Request body for reordering a collection (PUT .../items/order).
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ReorderRequest {
    /// New positions for every item being moved; applied in one transaction.
    pub order: Vec<ReorderEntry>,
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
            "/api/v1/collections/:id/items/order",
            put(reorder_collection_items),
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

/// List the default owner's collections, each with its member count. The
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
    State(service): State<CollectionService>,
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
            ))
        }
        (None, None) => None,
    };
    let collections = service.list(auth.id(), contains).await?;
    let result = collections
        .iter()
        .map(CollectionResponse::from_collection_with_count)
        .collect();
    Ok(Json(result))
}

/// Create a collection for the default owner.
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
    State(service): State<CollectionService>,
    _auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<CollectionResponse>, ApiError> {
    let collection = service.get(CollectionId::parse_str(&id)?).await?;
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
    State(service): State<CollectionService>,
    _auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<CollectionRequest>,
) -> Result<Json<CollectionResponse>, ApiError> {
    let collection = service
        .update_name(CollectionId::parse_str(&id)?, &body.name)
        .await?;
    Ok(Json(CollectionResponse::from_collection(
        &collection.collection,
        collection.item_count,
    )))
}

/// Delete a collection. Idempotent.
#[utoipa::path(
    delete,
    path = "/api/v1/collections/{id}",
    params(("id" = String, Path, description = "Collection id")),
    responses(
        (status = 204, description = "Collection deleted"),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "collections"
)]
pub async fn delete_collection(
    State(service): State<CollectionService>,
    _auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service.delete(CollectionId::parse_str(&id)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// List a collection's members as a mixed items+shows union, paginated and
/// fully enriched, in membership-position order — episodes never surface
/// (they collapse into their show), matching search/genre/person.
#[utoipa::path(
    get,
    path = "/api/v1/collections/{id}/items",
    params(
        ("id" = String, Path, description = "Collection id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated items and shows in the collection", body = PaginatedMixedItemsResponse),
        (status = 404, description = "Collection not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "collections"
)]
pub async fn get_collection_items(
    State(service): State<CollectionService>,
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
        .list_items(
            CollectionId::parse_str(&id)?,
            offset,
            limit,
            restriction.as_ref(),
            Some(auth.id()),
        )
        .await?;
    Ok(Json(PaginatedMixedItemsResponse::from_result(result)))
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
        (status = 422, description = "Negative position, or neither/none target id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "collections"
)]
pub async fn add_collection_item(
    State(service): State<CollectionService>,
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
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    service
        .add_item(
            CollectionId::parse_str(&id)?,
            media_item_id,
            show_id,
            body.position,
            restriction.as_ref(),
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
    State(service): State<CollectionService>,
    _auth: AuthUser,
    Path((id, item_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    // The `{itemId}` path slot serves both membership kinds (both are UUIDs) —
    // the service tries the item membership first, then the show membership.
    service
        .remove_membership(
            CollectionId::parse_str(&id)?,
            Some(ItemId::parse_str(&item_id)?),
            Some(ShowId::parse_str(&item_id)?),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Reorder a collection's items by replacing each item's position.
#[utoipa::path(
    put,
    path = "/api/v1/collections/{id}/items/order",
    params(("id" = String, Path, description = "Collection id")),
    request_body = ReorderRequest,
    responses(
        (status = 204, description = "Collection reordered"),
        (status = 404, description = "Collection not found", body = ErrorBody),
        (status = 422, description = "Negative position", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "collections"
)]
pub async fn reorder_collection_items(
    State(service): State<CollectionService>,
    _auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<ReorderRequest>,
) -> Result<StatusCode, ApiError> {
    let mut ordering: Vec<(ItemId, i64)> = Vec::with_capacity(body.order.len());
    for e in &body.order {
        ordering.push((ItemId::parse_str(&e.media_item_id)?, e.position));
    }
    service
        .reorder(CollectionId::parse_str(&id)?, &ordering)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::models::library::LibraryType;
    use mariner_core::write_actor::WriteActorHandle;
    use tower::util::ServiceExt;

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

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
        assert_eq!(body["items"][0]["path"], "/movies/example_title.mkv");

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

    #[tokio::test]
    async fn reorder_items_changes_positions() {
        let (state, token, _db) = authenticated_test_state().await;

        let item_a = seed_item(&_db.handle, "first").await;
        let item_b = seed_item(&_db.handle, "second").await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/collections")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"name":"ReorderTest"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let collection_id = body_json(res).await["id"].as_str().unwrap().to_owned();

        // Add both items with explicit positions (a=0, b=1).
        for (item, pos) in [(item_a.clone(), 0), (item_b.clone(), 1)] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/v1/collections/{collection_id}/items"))
                        .header("content-type", "application/json")
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::from(format!(
                            r#"{{"media_item_id":"{}","position":{}}}"#,
                            item, pos
                        )))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::NO_CONTENT);
        }

        // Verify initial order: a (pos 0), b (pos 1).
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
        assert_eq!(body["items"][0]["id"], item_a.to_string());
        assert_eq!(body["items"][1]["id"], item_b.to_string());

        // Reorder: swap a and b.
        let reorder_body = format!(
            r#"{{"order":[{{"media_item_id":"{}","position":1}},{{"media_item_id":"{}","position":0}}]}}"#,
            item_a, item_b,
        );
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/collections/{collection_id}/items/order"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(reorder_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        // Verify new order: b (pos 0), a (pos 1).
        let res = app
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
        assert_eq!(body["items"][0]["id"], item_b.to_string());
        assert_eq!(body["items"][1]["id"], item_a.to_string());
    }
}
