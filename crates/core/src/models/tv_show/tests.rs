use crate::models::error::ModelError;
use crate::write_actor::WriteActorHandle;
use uuid::Uuid;

use super::*;
use crate::domain::{LibraryId, ShowId};
use crate::models::LibraryType;
use crate::test_support;

fn now() -> i64 {
    test_support::now_secs()
}

async fn seed_library(handle: &WriteActorHandle) -> LibraryId {
    let lib = test_support::seed_library(handle, "TV Shows", LibraryType::Tv, "").await;
    lib.id
}

#[tokio::test]
async fn insert_and_query_tv_show() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;

    let show = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id.clone(),
            title: "Example Title".to_owned(),
            provider_id: Some("tmdb-tv-123".to_owned()),
            provider: Some("tmdb".to_owned()),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert TV show");

    assert_eq!(show.title, "Example Title");
    assert_eq!(show.library_id, lib_id);
    assert_eq!(show.provider_id.as_deref(), Some("tmdb-tv-123"));
    assert!(Uuid::parse_str(show.id.as_str()).is_ok());

    let found = find_by_id(&pool, show.id.clone())
        .await
        .expect("find_by_id");
    assert_eq!(found.id, show.id);
    assert_eq!(found.title, "Example Title");
}

#[tokio::test]
async fn find_by_id_returns_not_found_for_nonexistent_id() {
    let pool = test_support::test_pool().await;

    let missing = ShowId::new();
    let err = find_by_id(&pool, missing.clone())
        .await
        .expect_err("should fail");
    assert!(
        matches!(&err, ModelError::TvShowNotFound(id) if id == &missing.to_string()),
        "expected TvShowNotFound, got: {err}"
    );
}

#[tokio::test]
async fn find_by_library_id_returns_shows() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;

    let _show_a = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id.clone(),
            title: "Example Title".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show A");

    let _show_b = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id.clone(),
            title: "Example Title".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show B");

    let shows = find_by_library_id(&pool, lib_id)
        .await
        .expect("find_by_library_id");
    assert_eq!(shows.len(), 2);
    assert_eq!(shows[0].title, "Example Title"); // ordered by title
    assert_eq!(shows[1].title, "Example Title");
}

#[tokio::test]
async fn find_by_library_id_returns_empty_when_none() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib_id = seed_library(&db.handle).await;

    let shows = find_by_library_id(&pool, lib_id)
        .await
        .expect("find_by_library_id");
    assert!(shows.is_empty());
}

#[tokio::test]
async fn delete_show_succeeds_when_no_seasons() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;

    let show = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id,
            title: "Example Title".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");

    delete(&db.handle, show.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&pool, show.id)
        .await
        .expect_err("should be gone");
    assert!(matches!(&err, ModelError::TvShowNotFound(_)));
}

#[tokio::test]
async fn delete_nonexistent_show_is_noop() {
    let db = test_support::test_db().await;
    delete(&db.handle, ShowId::new())
        .await
        .expect("delete of missing id should be Ok");
}

#[tokio::test]
async fn delete_show_with_seasons_fails() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;

    let show = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id,
            title: "Example Title".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");

    // Insert a season under the show.
    let season = test_support::insert_tv_season(
        &db.handle,
        &crate::models::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    // Attempt to delete the show — should fail with FK constraint.
    let err = delete(&db.handle, show.id.clone())
        .await
        .expect_err("delete should fail");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );

    // The show and season should still exist.
    let found = find_by_id(&pool, show.id).await.expect("show still exists");
    assert_eq!(found.title, "Example Title");

    // Clean up season for test isolation.
    crate::models::tv_season::delete(&db.handle, season.id)
        .await
        .expect("cleanup season");
}

#[tokio::test]
async fn find_by_title_and_library_is_case_insensitive() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;

    // Insert with mixed case.
    test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id.clone(),
            title: "Example Title".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");

    // Query with lowercase.
    let found = find_by_title_and_library(&pool, "example_title", lib_id.clone())
        .await
        .expect("find");
    assert!(found.is_some(), "should find by lowercase");
    assert_eq!(found.unwrap().title, "Example Title");

    // Query with uppercase.
    let found = find_by_title_and_library(&pool, "EXAMPLE TITLE", lib_id.clone())
        .await
        .expect("find");
    assert!(found.is_some(), "should find by uppercase");

    // Non-matching title returns None.
    let found = find_by_title_and_library(&pool, "Nonsense", lib_id)
        .await
        .expect("find");
    assert!(found.is_none(), "should not find non-matching title");
}
