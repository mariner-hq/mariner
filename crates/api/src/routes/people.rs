//! Person browsing endpoints — list, detail, and paginated credits (MAR-020).
//!
//! Every response uses DTOs distinct from internal domain structs so that
//! future schema changes don't become API-breaking changes.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{PaginatedItemsResponse, PersonResponse};
use crate::routes::pagination::{clamp_pagination, PaginationParams};
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::domain::PersonId;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{BrowseService, PersonService};

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the people resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/people", get(list_people))
        .route("/api/v1/people/:id", get(get_person))
        .route("/api/v1/people/:id/credits", get(get_person_credits))
}

// ---------------------------------------------------------------------------
// Endpoints
// ---------------------------------------------------------------------------

/// List all people.
///
/// Returns every person ordered by name, each with the count of total credits
/// (cast + crew) they have across all media items.
#[utoipa::path(
    get,
    path = "/api/v1/people",
    responses(
        (status = 200, description = "List of people", body = Vec<PersonResponse>),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "people"
)]
pub async fn list_people(
    State(service): State<PersonService>,
    _auth: AuthUser,
) -> Result<Json<Vec<PersonResponse>>, ApiError> {
    let people = service.list_all().await?;

    let result = people
        .iter()
        .map(|p| PersonResponse::from_person(&p.person, p.credit_count))
        .collect();

    Ok(Json(result))
}

/// Get a single person by their id.
///
/// Returns detailed information including the total count of credits
/// (cast + crew) across all media items.
#[utoipa::path(
    get,
    path = "/api/v1/people/{id}",
    responses(
        (status = 200, description = "Person details", body = PersonResponse),
        (status = 404, description = "Person not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "people"
)]
pub async fn get_person(
    State(service): State<PersonService>,
    _auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<PersonResponse>, ApiError> {
    let p = service.get_by_id(PersonId::parse_str(&id)?).await?;

    Ok(Json(PersonResponse::from_person(&p.person, p.credit_count)))
}

/// Get paginated media items a person is credited in (cast or crew).
///
/// Each item includes effective metadata, genres, cast, and crew.
/// Items are ordered by path.
#[utoipa::path(
    get,
    path = "/api/v1/people/{id}/credits",
    params(
        ("id" = String, Path, description = "Person id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated items with effective metadata", body = PaginatedItemsResponse),
        (status = 404, description = "Person not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "people"
)]
pub async fn get_person_credits(
    State(service): State<BrowseService>,
    auth: AuthUser,
    Path(person_id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let result = service
        .list_person_items(
            PersonId::parse_str(&person_id)?,
            offset,
            limit,
            restriction.as_ref(),
        )
        .await?;

    Ok(Json(PaginatedItemsResponse::from_result(result)))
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
    use mariner_core::domain::{ItemId, LibraryId};
    use mariner_core::models::library::{insert, Library, LibraryType, NewLibrary};
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::media_metadata::{self, NewMediaMetadata};
    use mariner_core::models::person::{
        self as person_repo, NewMediaItemCast, NewMediaItemCrew, NewPerson,
    };
    use mariner_core::test_support::{now_secs, test_pool};
    use serde_json::Value;
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    async fn seed_library(pool: &SqlitePool) -> Library {
        let t = now_secs();
        insert(
            pool,
            &NewLibrary {
                name: format!("test_lib_person_api_{}", t),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed library")
    }

    async fn seed_item(pool: &SqlitePool, library_id: LibraryId) -> ItemId {
        let t = now_secs();
        let item = media_item::insert(
            pool,
            &NewMediaItem::builder()
                .library_id(library_id)
                .path(format!("/tmp/test_{}.mkv", t))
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
        .expect("seed item");
        item.id
    }

    async fn seed_metadata(pool: &SqlitePool, media_item_id: ItemId, title: &str) {
        let t = now_secs();
        media_metadata::insert(
            pool,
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

    async fn seed_person(pool: &SqlitePool, name: &str) -> mariner_core::models::Person {
        let t = now_secs();
        person_repo::insert(
            pool,
            &NewPerson {
                name: name.to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed person")
    }

    async fn body_json(response: axum::response::Response) -> Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    // -----------------------------------------------------------------------
    // List people
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn list_people_returns_empty_array_when_none() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/people")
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
    async fn list_people_returns_all_with_credit_counts() {
        let pool = test_pool().await;
        let lib = seed_library(&pool).await;
        let item_id = seed_item(&pool, lib.id).await;

        let keanu = seed_person(&pool, "Keanu Reeves").await;
        let nolan = seed_person(&pool, "Christopher Nolan").await;

        let t = now_secs();
        // Keanu as cast.
        person_repo::credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item_id.clone(),
                person_id: keanu.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit keanu");

        // Nolan as director.
        person_repo::credit_as_crew(
            &pool,
            &NewMediaItemCrew {
                media_item_id: item_id,
                person_id: nolan.id,
                job: "Director".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("credit nolan");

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
                    .uri("/api/v1/people")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let people = body.as_array().unwrap();
        assert_eq!(people.len(), 2);

        // Sorted by name: Christopher Nolan, Keanu Reeves.
        assert_eq!(people[0]["name"], "Christopher Nolan");
        assert_eq!(people[0]["credit_count"], 1);
        assert_eq!(people[1]["name"], "Keanu Reeves");
        assert_eq!(people[1]["credit_count"], 1);
    }

    // -----------------------------------------------------------------------
    // Get a single person
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn get_person_returns_person_by_id() {
        let pool = test_pool().await;
        let lib = seed_library(&pool).await;
        let item_id = seed_item(&pool, lib.id).await;

        let person = seed_person(&pool, "Keanu Reeves").await;
        let t = now_secs();
        person_repo::credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item_id,
                person_id: person.id.clone(),
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit");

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
                    .uri(format!("/api/v1/people/{}", person.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["id"], person.id.to_string());
        assert_eq!(body["name"], "Keanu Reeves");
        assert_eq!(body["credit_count"], 1);
    }

    #[tokio::test]
    async fn get_person_returns_404_for_nonexistent_id() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/people/00000000-0000-4000-8000-000000000000")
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

    // -----------------------------------------------------------------------
    // Person credits (paginated)
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn person_credits_returns_paginated_items_with_metadata() {
        let pool = test_pool().await;
        let lib = seed_library(&pool).await;
        let item_id = seed_item(&pool, lib.id).await;
        seed_metadata(&pool, item_id.clone(), "Example Title").await;

        let keanu = seed_person(&pool, "Keanu Reeves").await;
        let t = now_secs();
        person_repo::credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item_id,
                person_id: keanu.id.clone(),
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit");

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
                    .uri(format!("/api/v1/people/{}/credits", keanu.id))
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
        assert_eq!(items[0]["title"], "Example Title");
    }

    #[tokio::test]
    async fn person_credits_returns_404_for_nonexistent_person() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/people/00000000-0000-4000-8000-000000000000/credits")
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
    async fn person_credits_returns_empty_items_when_no_credits() {
        let pool = test_pool().await;
        let person = seed_person(&pool, "Unknown Person").await;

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
                    .uri(format!("/api/v1/people/{}/credits", person.id))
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
    async fn person_credits_returns_items_with_crew_only_credits() {
        let pool = test_pool().await;
        let lib = seed_library(&pool).await;
        let item_id = seed_item(&pool, lib.id).await;
        seed_metadata(&pool, item_id.clone(), "Example Title").await;

        let nolan = seed_person(&pool, "Christopher Nolan").await;
        let t = now_secs();
        person_repo::credit_as_crew(
            &pool,
            &person_repo::NewMediaItemCrew {
                media_item_id: item_id,
                person_id: nolan.id.clone(),
                job: "Director".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("credit");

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
                    .uri(format!("/api/v1/people/{}/credits", nolan.id))
                    .header("cookie", format!("mariner_session={token}"))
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
        assert_eq!(items[0]["title"], "Example Title");
        // Crew should be populated.
        let crew = items[0]["crew"].as_array().unwrap();
        assert_eq!(crew.len(), 1);
        assert_eq!(crew[0]["job"], "Director");
        assert_eq!(crew[0]["name"], "Christopher Nolan");
    }

    #[tokio::test]
    async fn person_credits_deduplicates_cast_and_crew_on_same_item() {
        let pool = test_pool().await;
        let lib = seed_library(&pool).await;
        let item_id = seed_item(&pool, lib.id).await;
        seed_metadata(&pool, item_id.clone(), "Example Title").await;

        let keanu = seed_person(&pool, "Keanu Reeves").await;
        let t = now_secs();

        // Keanu as cast.
        person_repo::credit_as_cast(
            &pool,
            &person_repo::NewMediaItemCast {
                media_item_id: item_id.clone(),
                person_id: keanu.id.clone(),
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("cast");

        // Keanu also as producer.
        person_repo::credit_as_crew(
            &pool,
            &person_repo::NewMediaItemCrew {
                media_item_id: item_id.clone(),
                person_id: keanu.id.clone(),
                job: "Producer".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("crew");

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
                    .uri(format!("/api/v1/people/{}/credits", keanu.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        // Same item should appear only once (deduplicated cast+crew).
        assert_eq!(body["total"], 1);
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["title"], "Example Title");
        // Both cast and crew should be populated on the item.
        let cast = items[0]["cast"].as_array().unwrap();
        assert_eq!(cast.len(), 1);
        assert_eq!(cast[0]["name"], "Keanu Reeves");
        let crew = items[0]["crew"].as_array().unwrap();
        assert_eq!(crew.len(), 1);
        assert_eq!(crew[0]["job"], "Producer");
    }
}
