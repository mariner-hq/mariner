//! Person browsing endpoints — list, detail, and paginated credits (MAR-020).
//!
//! Every response uses DTOs distinct from internal domain structs so that
//! future schema changes don't become API-breaking changes.

use crate::error::ApiError;
use crate::routes::dto::{
    cast_summaries_from_batch, crew_summaries_from_batch, genre_summaries_from_batch, ItemResponse,
    PaginatedItemsParams, PaginatedItemsResponse, PersonResponse,
};
use axum::extract::{Path, Query, State};
use axum::Json;
use mariner_core::domain::{ItemId, PersonId};
use mariner_core::models::genre;
use mariner_core::models::media_item;
use mariner_core::models::metadata_override;
use mariner_core::models::person;
use sqlx::SqlitePool;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

use super::libraries::clamp_pagination;
use super::libraries::PaginationParams;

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
    State(db): State<SqlitePool>,
) -> Result<Json<Vec<PersonResponse>>, ApiError> {
    let people = person::find_all(&db).await?;

    let ids: Vec<PersonId> = people.iter().map(|p| p.id).collect();
    let counts = person::count_credits_by_people_batch(&db, &ids).await?;

    let result = people
        .into_iter()
        .map(|p| {
            let credit_count = counts.get(&p.id).copied().unwrap_or(0);
            PersonResponse::from_person(&p, credit_count)
        })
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
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "people"
)]
pub async fn get_person(
    State(db): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<PersonResponse>, ApiError> {
    let p = person::find_by_id(&db, PersonId(id)).await?;
    let credit_count = person::count_credits_by_person(&db, p.id).await?;

    Ok(Json(PersonResponse::from_person(&p, credit_count)))
}

/// Get paginated media items a person is credited in (cast or crew).
///
/// Each item includes effective metadata, genres, cast, and crew.
/// Items are ordered by path.
#[utoipa::path(
    get,
    path = "/api/v1/people/{id}/credits",
    params(
        ("id" = i64, Path, description = "Person id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated items with effective metadata", body = PaginatedItemsResponse),
        (status = 404, description = "Person not found", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "people"
)]
pub async fn get_person_credits(
    State(db): State<SqlitePool>,
    Path(person_id): Path<i64>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    // Verify the person exists first (404 for bad id, not empty list).
    let _person = person::find_by_id(&db, PersonId(person_id)).await?;

    let (offset, limit) = clamp_pagination(params);
    let total = person::count_items_by_person(&db, PersonId(person_id)).await?;
    let items = media_item::find_by_person_id_paginated(
        &db,
        &media_item::FindByPersonPaginated {
            person_id: PersonId(person_id),
            offset,
            limit,
        },
    )
    .await?;

    // Fetch effective metadata, genres, cast, and crew in parallel batch round-trips.
    let item_ids: Vec<ItemId> = items.iter().map(|i| i.id).collect();
    let (metadata_map, genre_map, cast_map, crew_map) = tokio::try_join!(
        metadata_override::effective_metadata_batch(&db, &item_ids),
        genre::find_genres_for_items_batch(&db, &item_ids),
        person::find_cast_for_items_batch(&db, &item_ids),
        person::find_crew_for_items_batch(&db, &item_ids),
    )?;

    let mut item_responses = Vec::with_capacity(items.len());
    for item in items {
        let meta = metadata_map.get(&item.id);
        let genres = genre_summaries_from_batch(&genre_map, item.id);
        let cast = cast_summaries_from_batch(&cast_map, item.id);
        let crew = crew_summaries_from_batch(&crew_map, item.id);
        item_responses.push(
            ItemResponse::from_item(&item, meta)
                .with_genres(genres)
                .with_cast(cast)
                .with_crew(crew),
        );
    }

    Ok(Json(PaginatedItemsResponse::from_items(
        PaginatedItemsParams {
            items: item_responses,
            total,
            offset,
            limit,
        },
    )))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use axum::Router;
    use http_body_util::BodyExt;
    use mariner_core::domain::LibraryId;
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

    fn test_router(pool: SqlitePool) -> Router {
        Router::new()
            .route("/people", get(list_people))
            .route("/people/:id", get(get_person))
            .route("/people/:id/credits", get(get_person_credits))
            .with_state(pool)
    }

    async fn seed_library(pool: &SqlitePool) -> Library {
        let t = now_secs();
        insert(
            pool,
            &NewLibrary {
                name: format!("test_lib_person_api_{}", t),
                r#type: LibraryType::Movie,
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
            &NewMediaItem {
                library_id,
                path: format!("/tmp/test_{}.mkv", t),
                size: 1024,
                mtime: t,
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed item");
        item.id
    }

    async fn seed_metadata(pool: &SqlitePool, media_item_id: ItemId, title: &str) {
        let t = now_secs();
        media_metadata::insert(
            pool,
            &NewMediaMetadata {
                media_item_id,
                title: title.to_owned(),
                year: Some(2024),
                runtime: None,
                overview: None,
                poster_url: None,
                provider_id: Some("test".to_owned()),
                provider: Some("stub".to_owned()),
                release_date: None,
                vote_average: None,
                vote_count: None,
                created_at: t,
                updated_at: t,
            },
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
        let pool = test_pool().await;
        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/people")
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
                media_item_id: item_id,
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

        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/people")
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
                person_id: person.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit");

        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/people/{}", person.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["id"], person.id.as_i64());
        assert_eq!(body["name"], "Keanu Reeves");
        assert_eq!(body["credit_count"], 1);
    }

    #[tokio::test]
    async fn get_person_returns_404_for_nonexistent_id() {
        let pool = test_pool().await;
        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/people/9999")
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
        seed_metadata(&pool, item_id, "Example Title").await;

        let keanu = seed_person(&pool, "Keanu Reeves").await;
        let t = now_secs();
        person_repo::credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item_id,
                person_id: keanu.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit");

        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/people/{}/credits", keanu.id))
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
        let pool = test_pool().await;
        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/people/9999/credits")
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

        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/people/{}/credits", person.id))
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
        seed_metadata(&pool, item_id, "Example Title").await;

        let nolan = seed_person(&pool, "Christopher Nolan").await;
        let t = now_secs();
        person_repo::credit_as_crew(
            &pool,
            &person_repo::NewMediaItemCrew {
                media_item_id: item_id,
                person_id: nolan.id,
                job: "Director".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("credit");

        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/people/{}/credits", nolan.id))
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
        seed_metadata(&pool, item_id, "Example Title").await;

        let keanu = seed_person(&pool, "Keanu Reeves").await;
        let t = now_secs();

        // Keanu as cast.
        person_repo::credit_as_cast(
            &pool,
            &person_repo::NewMediaItemCast {
                media_item_id: item_id,
                person_id: keanu.id,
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
                media_item_id: item_id,
                person_id: keanu.id,
                job: "Producer".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("crew");

        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/people/{}/credits", keanu.id))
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
