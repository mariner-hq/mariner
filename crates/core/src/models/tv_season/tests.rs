use crate::models::error::ModelError;
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use uuid::Uuid;

use super::*;
use crate::domain::{SeasonId, ShowId};
use crate::models::{tv_show, LibraryType, NewTvShow};
use crate::test_support;

fn now() -> i64 {
    test_support::now_secs()
}

async fn seed_show(handle: &WriteActorHandle, _pool: &SqlitePool) -> ShowId {
    let lib = test_support::seed_library(handle, "TV Shows", LibraryType::Tv, "").await;
    test_support::seed_tv_show(handle, &lib.id, "Breaking Bad", None)
        .await
        .id
}

#[tokio::test]
async fn insert_and_query_tv_season() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let show_id = seed_show(&db.handle, &pool).await;

    let season = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show_id.clone(),
            season_number: 1,
            provider_id: Some("tmdb-tv-123-s1".to_owned()),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    assert_eq!(season.show_id, show_id);
    assert_eq!(season.season_number, 1);
    assert!(Uuid::parse_str(season.id.as_str()).is_ok());

    let found = find_by_id(&pool, season.id.clone())
        .await
        .expect("find_by_id");
    assert_eq!(found.id, season.id);
    assert_eq!(found.season_number, 1);
}

#[tokio::test]
async fn duplicate_season_number_in_same_show_is_rejected() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let show_id = seed_show(&db.handle, &pool).await;

    test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show_id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("first insert");

    let err = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id,
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect_err("duplicate season number should be rejected");

    assert!(
        matches!(&err, ModelError::DatabaseError(msg) if msg.contains("UNIQUE")),
        "expected DatabaseError with UNIQUE violation, got: {err:?}"
    );
}

#[tokio::test]
async fn same_season_number_different_shows_is_allowed() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let show_a_id = seed_show(&db.handle, &pool).await;

    // Get the library_id from the first show and create a second show there.
    let show_a = tv_show::find_by_id(&pool, show_a_id.clone())
        .await
        .expect("find show a");

    let show_b = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: show_a.library_id,
            title: "Better Call Saul".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show B");

    test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show_a_id,
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("season 1 in show A");

    test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show_b.id,
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("season 1 in show B (allowed)");
}

#[tokio::test]
async fn find_by_id_returns_not_found_for_nonexistent_id() {
    let pool = test_support::test_pool().await;

    let missing = SeasonId::new();
    let err = find_by_id(&pool, missing.clone())
        .await
        .expect_err("should fail");
    assert!(
        matches!(&err, ModelError::TvSeasonNotFound(id) if id == &missing.to_string()),
        "expected TvSeasonNotFound, got: {err}"
    );
}

#[tokio::test]
async fn find_by_show_id_returns_seasons_ordered() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let show_id = seed_show(&db.handle, &pool).await;

    test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show_id.clone(),
            season_number: 2,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("season 2");

    test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show_id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("season 1");

    let seasons = find_by_show_id(&pool, show_id)
        .await
        .expect("find_by_show_id");
    assert_eq!(seasons.len(), 2);
    assert_eq!(seasons[0].season_number, 1);
    assert_eq!(seasons[1].season_number, 2);
}

#[tokio::test]
async fn find_by_ids_loads_the_requested_seasons_in_any_order() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let show_id = seed_show(&db.handle, &pool).await;

    let season_a = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show_id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("season 1");
    let season_b = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show_id.clone(),
            season_number: 2,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("season 2");

    let seasons = find_by_ids(&pool, &[season_a.id.clone(), season_b.id.clone()])
        .await
        .expect("find_by_ids");
    let found: Vec<SeasonId> = seasons.into_iter().map(|s| s.id).collect();
    assert!(found.contains(&season_a.id));
    assert!(found.contains(&season_b.id));
}

#[tokio::test]
async fn find_by_ids_returns_empty_for_no_ids() {
    let pool = test_support::test_pool().await;
    let seasons = find_by_ids(&pool, &[]).await.expect("find_by_ids");
    assert!(seasons.is_empty());
}

#[tokio::test]
async fn find_by_show_id_returns_empty_when_none() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let show_id = seed_show(&db.handle, &pool).await;

    let seasons = find_by_show_id(&pool, show_id)
        .await
        .expect("find_by_show_id");
    assert!(seasons.is_empty());
}

#[tokio::test]
async fn delete_season_succeeds_when_no_media_items() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let show_id = seed_show(&db.handle, &pool).await;

    let season = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id,
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    delete(&db.handle, season.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&pool, season.id)
        .await
        .expect_err("should be gone");
    assert!(matches!(&err, ModelError::TvSeasonNotFound(_)));
}

#[tokio::test]
async fn delete_season_clears_its_trailers() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let show_id = seed_show(&db.handle, &pool).await;

    let season = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id,
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    // A season-level trailer (FK-RESTRICT on tv_seasons) — the delete handler
    // must clear it before removing the season row.
    db.handle
        .insert(
            crate::write_actor::WritePriority::Low,
            crate::write_actor::TableName::TvSeasonTrailers,
            vec![
                "id",
                "season_id",
                "provider",
                "provider_key",
                "name",
                "url",
                "created_at",
                "updated_at",
            ],
            vec![
                crate::write_actor::SqlValue::text(crate::domain::TrailerId::new().to_string()),
                crate::write_actor::SqlValue::text(season.id.to_string()),
                crate::write_actor::SqlValue::text("tmdb"),
                crate::write_actor::SqlValue::text("season-vid-1"),
                crate::write_actor::SqlValue::text("Season Trailer"),
                crate::write_actor::SqlValue::text("https://example.com/season.mp4"),
                crate::write_actor::SqlValue::integer(t),
                crate::write_actor::SqlValue::integer(t),
            ],
        )
        .await
        .expect("insert season trailer");

    delete(&db.handle, season.id.clone())
        .await
        .expect("delete should succeed even with a trailer row");

    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM tv_season_trailers WHERE season_id = ?1")
            .bind(season.id)
            .fetch_one(&pool)
            .await
            .expect("count season trailers");
    assert_eq!(remaining, 0, "season trailers cleared on delete");
}

#[tokio::test]
async fn delete_nonexistent_season_is_noop() {
    let db = test_support::test_db().await;
    delete(&db.handle, SeasonId::new())
        .await
        .expect("delete of missing id should be Ok");
}

#[tokio::test]
async fn delete_season_with_linked_media_items_fails() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let show_id = seed_show(&db.handle, &pool).await;

    let season = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show_id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    let lib_id = {
        let show = tv_show::find_by_id(&pool, show_id)
            .await
            .expect("find show");
        show.library_id
    };

    let _item = crate::models::media_item::insert(
        &db.handle,
        &crate::models::NewMediaItem::builder()
            .library_id(lib_id)
            .path("/tv/breaking_bad/s01e01.mkv".to_owned())
            .size(1_000_000_000)
            .mtime(t)
            .created_at(t)
            .updated_at(t)
            .season_id(Some(season.id.clone()))
            .episode_number(Some(1))
            .album_id(None)
            .track_number(None)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert media item");

    // The delete should fail on the foreign-key constraint.
    let err = delete(&db.handle, season.id.clone())
        .await
        .expect_err("delete should fail");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );

    let found = find_by_id(&pool, season.id)
        .await
        .expect("season still exists");
    assert_eq!(found.season_number, 1);
}
