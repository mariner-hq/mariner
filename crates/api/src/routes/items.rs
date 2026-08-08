//! Item detail endpoint — single media item with merged effective metadata.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::ItemResponse;
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::domain::ItemId;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::BrowseService;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the items resource.
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/items/:id", get(get_item))
}

/// Get a single media item with its effective metadata.
///
/// Returns the item's raw fields (path, size, etc.) together with merged
/// effective metadata from the provider and any manual overrides.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}",
    responses(
        (status = 200, description = "Item details with effective metadata", body = ItemResponse),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "items"
)]
pub async fn get_item(
    State(service): State<BrowseService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<ItemResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let enriched = service
        .get_item(ItemId::parse_str(&id)?, restriction.as_ref())
        .await?;
    Ok(Json(ItemResponse::from_enriched(&enriched)))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::models::library::{insert, LibraryType, NewLibrary};
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::media_metadata::{self, NewMediaMetadata};
    use mariner_core::test_support::{now_secs, test_pool};
    use tower::util::ServiceExt;

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn get_item_returns_item_with_metadata() {
        let pool = test_pool().await;

        let t = now_secs();
        let lib = insert(
            &pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed library");

        let item = media_item::insert(
            &pool,
            &NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path("/movies/example_title.mkv".to_owned())
                .size(2_000_000_000)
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
        .expect("seed item");

        media_metadata::insert(
            &pool,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Example Title".to_owned())
                .year(Some(2010))
                .runtime(Some(148))
                .overview(Some("A thief who steals corporate secrets...".to_owned()))
                .poster_url(None)
                .provider_id(Some("tmdb-27205".to_owned()))
                .provider(Some("tmdb".to_owned()))
                .release_date(Some("2010-07-16".to_owned()))
                .vote_average(Some(8.369))
                .vote_count(Some(35678))
                .content_rating(Some("PG-13".to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed metadata");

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

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;

        // Item fields
        assert_eq!(body["id"], item.id.to_string());
        assert_eq!(body["library_id"], lib.id.to_string());
        assert_eq!(body["path"], "/movies/example_title.mkv");
        assert_eq!(body["size"], 2_000_000_000);

        // Merged metadata fields
        assert_eq!(body["title"], "Example Title");
        assert_eq!(body["year"], 2010);
        assert_eq!(body["runtime"], 148);
        assert_eq!(body["overview"], "A thief who steals corporate secrets...");
        assert!(body["poster_url"].is_null());
        assert_eq!(body["provider_id"], "tmdb-27205");
        assert_eq!(body["provider"], "tmdb");
        assert_eq!(body["release_date"], "2010-07-16");
        assert!((body["vote_average"].as_f64().unwrap() - 8.369).abs() < 0.001);
        assert_eq!(body["vote_count"], 35678);
        assert_eq!(body["content_rating"], "PG-13");
        assert!(!body["has_overrides"].as_bool().unwrap());
        assert!(body["genres"].is_array());
        assert!(body["cast"].is_array());
        assert!(body["crew"].is_array());
    }

    #[tokio::test]
    async fn get_item_returns_404_for_nonexistent_id() {
        let (state, token) = crate::test_helpers::authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = body_json(res).await;
        assert_eq!(body["code"], "not_found");
        assert!(body["message"]
            .as_str()
            .unwrap()
            .contains("00000000-0000-4000-8000-000000000000"));
    }

    #[tokio::test]
    async fn get_item_returns_422_for_malformed_id() {
        let (state, token) = crate::test_helpers::authenticated_test_state().await;
        let app = router().with_state(state);

        // A non-UUID path segment is a client error (422), not a missing
        // item (404) — ids are validated at the boundary (ADR-030).
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/not-a-uuid")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_json(res).await;
        assert_eq!(body["code"], "unprocessable_entity");
        assert!(body["message"].as_str().unwrap().contains("not-a-uuid"));
    }

    #[tokio::test]
    async fn get_item_returns_null_metadata_when_no_metadata_row() {
        let pool = test_pool().await;

        let t = now_secs();
        let lib = insert(
            &pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed library");

        let item = media_item::insert(
            &pool,
            &NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path("/movies/unknown.mkv".to_owned())
                .size(500_000_000)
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
        .expect("seed item");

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

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(body["title"].is_null());
        assert!(!body["has_overrides"].as_bool().unwrap());
        assert!(body["genres"].is_array());
        assert!(body["cast"].is_array());
        assert!(body["crew"].is_array());
    }
}
