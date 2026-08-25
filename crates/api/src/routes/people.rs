//! Person browsing endpoints — list, detail, and paginated credits.
//!
//! Every response uses DTOs distinct from internal domain structs so that
//! future schema changes don't become API-breaking changes.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{PaginatedLibraryItemsResponse, PaginatedPeopleResponse, PersonResponse};
use crate::routes::pagination::{clamp_pagination, PaginationParams};
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::domain::PersonId;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::PersonService;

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

/// List people, ordered by credit count (descending), paginated.
///
/// Returns one page of people, each with the count of total credits
/// (cast + crew) they have across all media items.
#[utoipa::path(
    get,
    path = "/api/v1/people",
    params(
        ("offset" = Option<i64>, Query, description = "Number of people to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum people to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated people ordered by credit count", body = PaginatedPeopleResponse),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "people"
)]
pub async fn list_people(
    State(service): State<PersonService>,
    _auth: AuthUser,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedPeopleResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let (people, total) = service.list_paginated(offset, limit).await?;

    let people = people
        .iter()
        .map(|p| PersonResponse::from_person(&p.person, p.credit_count))
        .collect();

    Ok(Json(PaginatedPeopleResponse::from_result(
        people, total, offset, limit,
    )))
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

/// Get paginated media items and shows a person is credited in (cast or crew).
///
/// Each entry is a movie/track with effective metadata, genres, cast, and crew
/// or a TV show — episodes never surface directly, they roll up into their
/// show (same semantic as search). Entries are ordered by title across the
/// combined items+shows union.
#[utoipa::path(
    get,
    path = "/api/v1/people/{id}/credits",
    params(
        ("id" = String, Path, description = "Person id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Structured library entries", body = PaginatedLibraryItemsResponse),
        (status = 404, description = "Person not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "people"
)]
pub async fn get_person_credits(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(person_id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedLibraryItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    // MAR-033: scope the credits listing to the viewer's granted libraries.
    let allowed = state
        .library_service
        .accessible_library_ids(auth.is_admin(), &auth.id())
        .await?;
    let result = state
        .browse_service
        .list_person_items(
            PersonId::parse_str(&person_id)?,
            offset,
            limit,
            restriction.as_ref(),
            Some(auth.id()),
            allowed.as_deref(),
        )
        .await?;

    Ok(Json(PaginatedLibraryItemsResponse::from_result(result)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::domain::{ItemId, LibraryId, SeasonId};
    use mariner_core::models::library::{Library, LibraryType};
    use mariner_core::models::media_metadata::NewMediaMetadata;
    use mariner_core::models::person::{NewMediaItemCast, NewMediaItemCrew};
    use mariner_core::test_support::now_secs;
    use mariner_core::write_actor::WriteActorHandle;
    use tower::util::ServiceExt;

    async fn seed_library(handle: &WriteActorHandle) -> Library {
        let t = now_secs();
        mariner_core::test_support::seed_library(
            handle,
            &format!("test_lib_person_api_{}", t),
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

    async fn seed_person(handle: &WriteActorHandle, name: &str) -> mariner_core::models::Person {
        mariner_core::test_support::seed_person(handle, name).await
    }

    async fn seed_tv_library(handle: &WriteActorHandle) -> Library {
        let t = now_secs();
        mariner_core::test_support::seed_library(
            handle,
            &format!("test_lib_person_tv_{t}"),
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
    async fn list_people_returns_empty_array_when_none() {
        let (state, token, _db) = authenticated_test_state().await;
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
        assert_eq!(body["total"], 0);
        assert!(body["people"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn list_people_returns_all_with_credit_counts() {
        let (state, token, _db) = authenticated_test_state().await;
        let lib = seed_library(&_db.handle).await;
        let item_a = seed_item_at(&_db.handle, lib.id.clone(), "/tmp/person_a.mkv").await;
        let item_b = seed_item_at(&_db.handle, lib.id, "/tmp/person_b.mkv").await;

        // "Zoe Saldana" credits on BOTH items (2 credits) — her name sorts
        // after "Al Pacino" alphabetically, so credit-count ordering is what
        // puts her first.
        let zoe = seed_person(&_db.handle, "Zoe Saldana").await;
        let al = seed_person(&_db.handle, "Al Pacino").await;

        let t = now_secs();
        for item_id in [item_a.clone(), item_b.clone()] {
            mariner_core::test_support::credit_as_cast(
                &_db.handle,
                &NewMediaItemCast {
                    media_item_id: item_id,
                    person_id: zoe.id.clone(),
                    character_name: Some("Neytiri".to_owned()),
                    billing_order: Some(1),
                    created_at: t,
                },
            )
            .await
            .expect("credit zoe");
        }
        // Al as director on one item.
        mariner_core::test_support::credit_as_crew(
            &_db.handle,
            &NewMediaItemCrew {
                media_item_id: item_a,
                person_id: al.id,
                job: "Director".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("credit al");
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
        assert_eq!(body["total"], 2);
        let people = body["people"].as_array().unwrap();
        assert_eq!(people.len(), 2);

        // Ordered by credit count DESC: Zoe (2) before Al (1), despite the
        // name order being the reverse.
        assert_eq!(people[0]["name"], "Zoe Saldana");
        assert_eq!(people[0]["credit_count"], 2);
        assert_eq!(people[1]["name"], "Al Pacino");
        assert_eq!(people[1]["credit_count"], 1);
    }

    #[tokio::test]
    async fn list_people_paginates_by_credit_count() {
        let (state, token, _db) = authenticated_test_state().await;
        let lib = seed_library(&_db.handle).await;
        let item_a = seed_item_at(&_db.handle, lib.id.clone(), "/tmp/page_a.mkv").await;
        let item_b = seed_item_at(&_db.handle, lib.id, "/tmp/page_b.mkv").await;

        let three = seed_person(&_db.handle, "Three Credits").await;
        let two = seed_person(&_db.handle, "Two Credits").await;
        let one = seed_person(&_db.handle, "One Credit").await;

        let t = now_secs();
        // one → 1 credit (item_a); two → 2 credits (item_a + item_b);
        // three → 3 credits (item_a cast ×2 + item_b cast ×1 — a person can
        // hold multiple cast rows per item, and each row counts).
        mariner_core::test_support::credit_as_cast(
            &_db.handle,
            &NewMediaItemCast {
                media_item_id: item_a.clone(),
                person_id: one.id.clone(),
                character_name: None,
                billing_order: None,
                created_at: t,
            },
        )
        .await
        .expect("1 credit");
        mariner_core::test_support::credit_as_cast(
            &_db.handle,
            &NewMediaItemCast {
                media_item_id: item_a.clone(),
                person_id: two.id.clone(),
                character_name: None,
                billing_order: None,
                created_at: t,
            },
        )
        .await
        .expect("2a");
        mariner_core::test_support::credit_as_cast(
            &_db.handle,
            &NewMediaItemCast {
                media_item_id: item_b.clone(),
                person_id: two.id,
                character_name: None,
                billing_order: None,
                created_at: t,
            },
        )
        .await
        .expect("2b");
        mariner_core::test_support::credit_as_cast(
            &_db.handle,
            &NewMediaItemCast {
                media_item_id: item_a.clone(),
                person_id: three.id.clone(),
                character_name: None,
                billing_order: None,
                created_at: t,
            },
        )
        .await
        .expect("3a");
        mariner_core::test_support::credit_as_cast(
            &_db.handle,
            &NewMediaItemCast {
                media_item_id: item_b.clone(),
                person_id: three.id.clone(),
                character_name: None,
                billing_order: None,
                created_at: t,
            },
        )
        .await
        .expect("3b");
        mariner_core::test_support::credit_as_cast(
            &_db.handle,
            &NewMediaItemCast {
                media_item_id: item_a,
                person_id: three.id,
                character_name: None,
                billing_order: None,
                created_at: t,
            },
        )
        .await
        .expect("3c");

        let app = router().with_state(state);

        // Page 1: top-2 by credits → three (3), two (2).
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/people?limit=2")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 3);
        assert_eq!(body["offset"], 0);
        assert_eq!(body["limit"], 2);
        let people = body["people"].as_array().unwrap();
        assert_eq!(people.len(), 2);
        assert_eq!(people[0]["name"], "Three Credits");
        assert_eq!(people[0]["credit_count"], 3);
        assert_eq!(people[1]["name"], "Two Credits");
        assert_eq!(people[1]["credit_count"], 2);

        // Page 2: the remaining person.
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/people?limit=2&offset=2")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 3);
        let people = body["people"].as_array().unwrap();
        assert_eq!(people.len(), 1);
        assert_eq!(people[0]["name"], "One Credit");
        assert_eq!(people[0]["credit_count"], 1);
    }

    #[tokio::test]
    async fn get_person_returns_person_by_id() {
        let (state, token, _db) = authenticated_test_state().await;
        let lib = seed_library(&_db.handle).await;
        let item_id = seed_item(&_db.handle, lib.id).await;

        let person = seed_person(&_db.handle, "Keanu Reeves").await;
        let t = now_secs();
        mariner_core::test_support::credit_as_cast(
            &_db.handle,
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
        let (state, token, _db) = authenticated_test_state().await;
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

    #[tokio::test]
    async fn person_credits_returns_paginated_items_with_metadata() {
        let (state, token, _db) = authenticated_test_state().await;
        let lib = seed_library(&_db.handle).await;
        let item_id = seed_item(&_db.handle, lib.id).await;
        seed_metadata(&_db.handle, item_id.clone(), "Example Title").await;

        let keanu = seed_person(&_db.handle, "Keanu Reeves").await;
        let t = now_secs();
        mariner_core::test_support::credit_as_cast(
            &_db.handle,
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
        assert_eq!(items[0]["item"]["title"], "Example Title");
    }

    #[tokio::test]
    async fn person_credits_returns_404_for_nonexistent_person() {
        let (state, token, _db) = authenticated_test_state().await;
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
        let (state, token, _db) = authenticated_test_state().await;
        let person = seed_person(&_db.handle, "Unknown Person").await;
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
        let (state, token, _db) = authenticated_test_state().await;
        let lib = seed_library(&_db.handle).await;
        let item_id = seed_item(&_db.handle, lib.id).await;
        seed_metadata(&_db.handle, item_id.clone(), "Example Title").await;

        let nolan = seed_person(&_db.handle, "Christopher Nolan").await;
        let t = now_secs();
        mariner_core::test_support::credit_as_crew(
            &_db.handle,
            &NewMediaItemCrew {
                media_item_id: item_id,
                person_id: nolan.id.clone(),
                job: "Director".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("credit");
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
        assert_eq!(items[0]["item"]["title"], "Example Title");
        // Crew should be populated.
        let crew = items[0]["item"]["crew"].as_array().unwrap();
        assert_eq!(crew.len(), 1);
        assert_eq!(crew[0]["job"], "Director");
        assert_eq!(crew[0]["name"], "Christopher Nolan");
    }

    #[tokio::test]
    async fn person_credits_deduplicates_cast_and_crew_on_same_item() {
        let (state, token, _db) = authenticated_test_state().await;
        let lib = seed_library(&_db.handle).await;
        let item_id = seed_item(&_db.handle, lib.id).await;
        seed_metadata(&_db.handle, item_id.clone(), "Example Title").await;

        let keanu = seed_person(&_db.handle, "Keanu Reeves").await;
        let t = now_secs();

        // Keanu as cast.
        mariner_core::test_support::credit_as_cast(
            &_db.handle,
            &NewMediaItemCast {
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
        mariner_core::test_support::credit_as_crew(
            &_db.handle,
            &NewMediaItemCrew {
                media_item_id: item_id.clone(),
                person_id: keanu.id.clone(),
                job: "Producer".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("crew");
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
        assert_eq!(items[0]["item"]["title"], "Example Title");
        // Both cast and crew should be populated on the item.
        let cast = items[0]["item"]["cast"].as_array().unwrap();
        assert_eq!(cast.len(), 1);
        assert_eq!(cast[0]["name"], "Keanu Reeves");
        let crew = items[0]["item"]["crew"].as_array().unwrap();
        assert_eq!(crew.len(), 1);
        assert_eq!(crew[0]["job"], "Producer");
    }

    #[tokio::test]
    async fn person_credits_roll_episodes_up_into_their_show() {
        let (state, token, _db) = authenticated_test_state().await;
        let tv_lib = seed_tv_library(&_db.handle).await;
        let show =
            mariner_core::test_support::seed_tv_show(&_db.handle, &tv_lib.id, "Example Title", None)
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

        let actor = seed_person(&_db.handle, "Keanu Reeves").await;
        let t = now_secs();
        mariner_core::test_support::credit_as_cast(
            &_db.handle,
            &NewMediaItemCast {
                media_item_id: ep,
                person_id: actor.id.clone(),
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/people/{}/credits", actor.id))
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
        // The episode rolls up into the show's season subtree — there is no
        // flat episode item and no episode_count on the show.
        let seasons = items[0]["seasons"].as_array().unwrap();
        assert_eq!(seasons.len(), 1);
        let episodes = seasons[0]["episodes"].as_array().unwrap();
        assert_eq!(episodes.len(), 1);
        assert_eq!(episodes[0]["title"], "Pilot");
    }

    #[tokio::test]
    async fn person_credits_hides_restricted_shows_from_restricted_kids() {
        let (state, admin_token, _db) = authenticated_test_state().await;
        let tv_lib = seed_tv_library(&_db.handle).await;
        let show = mariner_core::test_support::seed_tv_show(
            &_db.handle,
            &tv_lib.id,
            "R-rated Person Show",
            Some("R"),
        )
        .await;
        let season = mariner_core::test_support::seed_tv_season(&_db.handle, &show.id, 1).await;
        let ep = seed_episode(
            &_db.handle,
            tv_lib.id,
            season.id,
            "Pilot",
            "/tv/rrated_person/s01e01.mkv",
        )
        .await;

        let actor = seed_person(&_db.handle, "Keanu Reeves").await;
        let t = now_secs();
        mariner_core::test_support::credit_as_cast(
            &_db.handle,
            &NewMediaItemCast {
                media_item_id: ep,
                person_id: actor.id.clone(),
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit");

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

        // A PG-13 kid must not see the R-rated show — neither in the list nor
        // the union total.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/people/{}/credits", actor.id))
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

        // Admins are never restricted — the same person's credits surface the show.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/people/{}/credits", actor.id))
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
        assert_eq!(items[0]["show"]["title"], "R-rated Person Show");
    }

    #[tokio::test]
    async fn person_credits_paginates_combined_items_and_shows_in_title_order() {
        let (state, token, _db) = authenticated_test_state().await;
        let actor = seed_person(&_db.handle, "Keanu Reeves").await;

        // Two movies the actor is credited on directly.
        let movie_lib = seed_library(&_db.handle).await;
        let m1 = seed_item_at(
            &_db.handle,
            movie_lib.id.clone(),
            "/movies/delta_person.mkv",
        )
        .await;
        seed_metadata(&_db.handle, m1.clone(), "Delta Movie").await;
        let m2 = seed_item_at(&_db.handle, movie_lib.id, "/movies/gamma_person.mkv").await;
        seed_metadata(&_db.handle, m2.clone(), "Gamma Movie").await;

        // Two shows whose episodes the actor is credited on.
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
            mariner_core::test_support::credit_as_cast(
                &_db.handle,
                &NewMediaItemCast {
                    media_item_id: item,
                    person_id: actor.id.clone(),
                    character_name: Some("Neo".to_owned()),
                    billing_order: Some(1),
                    created_at: t,
                },
            )
            .await
            .expect("credit");
        }
        let app = router().with_state(state);

        // Page 1: the shows — their titles sort ahead of the movies'.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/people/{}/credits?limit=2", actor.id))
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

        // Page 2: the movies, in the same combined title order.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/people/{}/credits?limit=2&offset=2",
                        actor.id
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
}
