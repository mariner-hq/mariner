use crate::LibraryId;
use crate::models::error::ModelError;
use crate::models::{NewMediaItem, PipelineStatus, ScanStatus};

use super::*;
use crate::test_support;

#[tokio::test]
async fn insert_and_query_library() {
    let db = test_support::test_db().await;

    let lib =
        test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;
    let t = lib.created_at;

    assert_eq!(lib.name, "Movies");
    assert_eq!(lib.r#type, LibraryType::Movie, "");
    assert_eq!(lib.path, "/media/movies");
    assert_eq!(lib.last_scan_at, None);
    assert_eq!(lib.scan_status, ScanStatus::Idle);
    assert_eq!(lib.created_at, t);
    assert_eq!(lib.updated_at, t);
    assert!(!lib.id.as_str().is_empty(), "should have a generated id");

    let found = find_by_id(&db.pool, lib.id.clone())
        .await
        .expect("find_by_id");
    assert_eq!(found.id, lib.id);
}

#[tokio::test]
async fn insert_duplicate_name_is_rejected() {
    let db = test_support::test_db().await;

    test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;

    let err = insert(
        &db.handle,
        &NewLibrary {
            name: "Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: "/media/other".to_owned(),
            trickplay_enabled: true,
            language: None,
            created_at: test_support::now_secs(),
            updated_at: test_support::now_secs(),
        },
    )
    .await
    .expect_err("duplicate name should be rejected");

    assert!(
        matches!(&err, ModelError::DuplicateLibrary(name) if name == "Movies"),
        "expected DuplicateLibrary, got {err:?}"
    );
}

#[tokio::test]
async fn insert_allows_same_path_under_different_names() {
    let db = test_support::test_db().await;

    // The UNIQUE constraint is on name, not path, so two libraries may point at
    // the same folder.
    test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/media").await;
    test_support::seed_library(
        &db.handle,
        "Home Videos",
        LibraryType::Other,
        "/media/media",
    )
    .await;
}

#[tokio::test]
async fn find_by_path_returns_row_when_present() {
    let db = test_support::test_db().await;

    test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;

    let found = find_by_path(&db.pool, "/media/movies")
        .await
        .expect("find_by_path");
    assert_eq!(found.map(|l| l.name).as_deref(), Some("Movies"));
}

#[tokio::test]
async fn find_by_path_returns_none_when_absent() {
    let pool = test_support::test_pool().await;

    let found = find_by_path(&pool, "/media/does-not-exist")
        .await
        .expect("find_by_path");
    assert!(found.is_none(), "no row should match an unknown path");
}

#[tokio::test]
async fn find_by_id_returns_not_found_for_nonexistent_id() {
    let pool = test_support::test_pool().await;
    let missing = LibraryId::new();

    let err = find_by_id(&pool, missing.clone())
        .await
        .expect_err("should fail");

    assert!(
        matches!(&err, ModelError::LibraryNotFound(id) if id == missing.as_str()),
        "expected LibraryNotFound, got: {err}"
    );
}

#[tokio::test]
async fn find_by_name_returns_not_found_for_nonexistent_name() {
    let pool = test_support::test_pool().await;

    let err = find_by_name(&pool, "DoesNotExist")
        .await
        .expect_err("should fail");

    assert!(
        matches!(&err, ModelError::LibraryNotFound(name) if name == "DoesNotExist"),
        "expected LibraryNotFound(\"DoesNotExist\"), got: {err}"
    );
}

#[tokio::test]
async fn find_all_returns_all_libraries() {
    let db = test_support::test_db().await;

    test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;
    test_support::seed_library(&db.handle, "TV Shows", LibraryType::Tv, "/media/tv").await;

    let all = find_all(&db.pool).await.expect("find_all");
    assert_eq!(all.len(), 2);

    assert_eq!(all[0].name, "Movies");
    assert_eq!(all[1].name, "TV Shows");
}

#[tokio::test]
async fn find_all_returns_empty_vec_when_empty() {
    let pool = test_support::test_pool().await;

    let all = find_all(&pool).await.expect("find_all on empty db");
    assert!(all.is_empty());
}

#[tokio::test]
async fn update_library_name_and_type() {
    let db = test_support::test_db().await;

    let lib =
        test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;

    let updated = update(
        &db.pool,
        &db.handle,
        &UpdateLibrary {
            id: lib.id.clone(),
            name: "Films".to_owned(),
            r#type: LibraryType::Other,
            path: None,
            trickplay_enabled: None,
            language: None,
        },
    )
    .await
    .expect("update library");

    assert_eq!(updated.id, lib.id);
    assert_eq!(updated.name, "Films");
    assert_eq!(updated.r#type, LibraryType::Other, "");
    assert_eq!(updated.path, "/media/movies");
    assert_eq!(updated.created_at, lib.created_at);
    assert!(
        updated.updated_at >= lib.updated_at,
        "updated_at should not have regressed"
    );
}

#[tokio::test]
async fn update_library_path() {
    let db = test_support::test_db().await;

    let lib =
        test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;

    let updated = update(
        &db.pool,
        &db.handle,
        &UpdateLibrary {
            id: lib.id.clone(),
            name: "Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: Some("/media/films".to_owned()),
            trickplay_enabled: None,
            language: None,
        },
    )
    .await
    .expect("update library");

    assert_eq!(updated.path, "/media/films");
}

#[tokio::test]
async fn update_nonexistent_library_returns_not_found() {
    let db = test_support::test_db().await;
    let missing = LibraryId::new();

    let err = update(
        &db.pool,
        &db.handle,
        &UpdateLibrary {
            id: missing.clone(),
            name: "Ghost".to_owned(),
            r#type: LibraryType::Music,
            path: None,
            trickplay_enabled: None,
            language: None,
        },
    )
    .await
    .expect_err("should fail");

    assert!(
        matches!(&err, ModelError::LibraryNotFound(id) if id == missing.as_str()),
        "expected LibraryNotFound, got: {err}"
    );
}

#[tokio::test]
async fn scan_status_functions_round_trip() {
    let db = test_support::test_db().await;

    let lib =
        test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;

    set_scan_status(&db.handle, lib.id.clone(), ScanStatus::Scanning)
        .await
        .expect("set scanning");
    let scanning = find_by_id(&db.pool, lib.id.clone()).await.expect("find");
    assert_eq!(scanning.scan_status, ScanStatus::Scanning);

    let completed_at = test_support::now_secs();
    record_scan_completed(&db.handle, lib.id.clone(), completed_at)
        .await
        .expect("record completed");
    let done = find_by_id(&db.pool, lib.id).await.expect("find");
    assert_eq!(done.scan_status, ScanStatus::Idle);
    assert_eq!(done.last_scan_at, Some(completed_at));
}

#[tokio::test]
async fn insert_returns_idle_pipeline_status() {
    // Fresh rows must read back as idle/0 — the state a new library starts in.
    let db = test_support::test_db().await;

    let lib =
        test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;

    assert_eq!(lib.enrichment_status, PipelineStatus::Idle);
    assert_eq!(lib.enrichment_done, 0);
    assert_eq!(lib.enrichment_total, 0);
    assert_eq!(lib.enrichment_failed, 0);
    assert_eq!(lib.probe_status, PipelineStatus::Idle);
    assert_eq!(lib.probe_done, 0);
    assert_eq!(lib.probe_total, 0);
    assert_eq!(lib.probe_failed, 0);

    let found = find_by_id(&db.pool, lib.id.clone()).await.expect("find");
    assert_eq!(found.enrichment_status, PipelineStatus::Idle);
    assert_eq!(found.probe_status, PipelineStatus::Idle);
}

#[tokio::test]
async fn pipeline_status_round_trips_via_generic_update() {
    let db = test_support::test_db().await;
    let lib =
        test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;

    let wa = &db.handle;
    wa.update(
        crate::write_actor::WritePriority::Low,
        crate::write_actor::TableName::Libraries,
        vec![
            "enrichment_status",
            "enrichment_done",
            "enrichment_total",
            "enrichment_failed",
        ],
        vec![
            crate::write_actor::SqlValue::text("running"),
            crate::write_actor::SqlValue::integer(0),
            crate::write_actor::SqlValue::integer(17),
            crate::write_actor::SqlValue::integer(0),
        ],
        vec!["id"],
        vec![crate::write_actor::SqlValue::text(lib.id.as_str())],
    )
    .await
    .expect("write running");

    let running = find_by_id(&db.pool, lib.id.clone()).await.expect("find");
    assert_eq!(running.enrichment_status, PipelineStatus::Running);
    assert_eq!(running.enrichment_total, 17);

    wa.update(
        crate::write_actor::WritePriority::Low,
        crate::write_actor::TableName::Libraries,
        vec![
            "enrichment_status",
            "enrichment_done",
            "enrichment_total",
            "enrichment_failed",
        ],
        vec![
            crate::write_actor::SqlValue::text("done"),
            crate::write_actor::SqlValue::integer(17),
            crate::write_actor::SqlValue::integer(17),
            crate::write_actor::SqlValue::integer(4),
        ],
        vec!["id"],
        vec![crate::write_actor::SqlValue::text(lib.id.as_str())],
    )
    .await
    .expect("write done");

    let done = find_by_id(&db.pool, lib.id).await.expect("find");
    assert_eq!(done.enrichment_status, PipelineStatus::Done);
    assert_eq!(done.enrichment_done, 17);
    assert_eq!(done.enrichment_total, 17);
    assert_eq!(done.enrichment_failed, 4);
}

#[tokio::test]
async fn pipeline_status_decode_errors_on_unknown_value() {
    // Corrupt status values must fail loudly, never decode to a silent Idle.
    let db = test_support::test_db().await;
    let lib =
        test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;

    db.handle
        .update(
            crate::write_actor::WritePriority::Low,
            crate::write_actor::TableName::Libraries,
            vec!["probe_status"],
            vec![crate::write_actor::SqlValue::text("bogus")],
            vec!["id"],
            vec![crate::write_actor::SqlValue::text(lib.id.as_str())],
        )
        .await
        .expect("write corrupt status");

    let err = find_by_id(&db.pool, lib.id)
        .await
        .expect_err("corrupt status must not decode");
    assert!(
        matches!(&err, ModelError::DatabaseError(msg) if msg.contains("invalid pipeline_status value")),
        "expected invalid pipeline_status value error, got: {err}"
    );
}

#[tokio::test]
async fn delete_library_without_media_succeeds() {
    let db = test_support::test_db().await;

    let lib =
        test_support::seed_library(&db.handle, "Music", LibraryType::Music, "/media/music").await;

    delete_cascade(&db.handle, lib.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&db.pool, lib.id)
        .await
        .expect_err("should be gone");
    assert!(matches!(&err, ModelError::LibraryNotFound(_)));
}

#[tokio::test]
async fn delete_nonexistent_library_is_noop() {
    let db = test_support::test_db().await;

    // Deleting a non-existent id is not an error — DELETE matches zero rows.
    delete_cascade(&db.handle, LibraryId::new())
        .await
        .expect("delete of missing id should be Ok");
}

#[tokio::test]
async fn delete_library_removes_items_and_dependents() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib =
        test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;

    // An item with metadata + override + favorite + playback state, so every
    // RESTRICT chain that would block a plain DELETE is exercised.
    let item = crate::models::media_item::insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path("/movies/test.mkv".to_owned())
            .size(1_000_000_000)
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
    .expect("insert media item");

    let item_id = item.id.clone();

    let user = test_support::seed_user(&db.handle, "owner", true).await;

    test_support::insert_media_metadata(
        &db.handle,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(item_id.clone())
            .title("Test".to_owned())
            .year(None)
            .runtime(None)
            .overview(None)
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
            .expect("valid metadata"),
    )
    .await
    .expect("insert metadata");

    crate::models::metadata_override::insert(
        &db.handle,
        &crate::models::NewMetadataOverride {
            media_item_id: item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "Override".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert override");

    crate::models::favorite::add(&db.pool, &db.handle, user.id.clone(), item_id.clone())
        .await
        .expect("insert favorite");

    // A library-scoped share token that must be removed before the library.
    crate::models::share_token::insert(
        &db.handle,
        &crate::models::NewShareToken {
            id: crate::ShareTokenId::new(),
            token: "tok-1".to_owned(),
            scope: crate::models::ShareScope::Library,
            library_id: Some(lib.id.clone()),
            item_id: None,
            created_by: user.id.clone(),
            created_at: t,
            expires_at: None,
        },
    )
    .await
    .expect("insert share token");

    // A CASCADE child the explicit delete statement list does not touch; sqlx
    // enables `PRAGMA foreign_keys`, so it must go with the item — a deleted
    // library must not leave orphaned resume states.
    crate::models::playback_state::upsert(
        &db.pool,
        &db.handle,
        &crate::models::playback_state::UpsertPlaybackState {
            user_id: user.id.clone(),
            media_item_id: item_id.clone(),
            position_seconds: 120.0,
            duration_seconds: 600.0,
            completion: crate::models::CompletionUpdate::Set(false),
            updated_at: t,
        },
    )
    .await
    .expect("insert playback state");

    let actor = test_support::seed_person(&db.handle, "Keanu Reeves").await;
    test_support::credit_as_cast(
        &db.handle,
        &crate::models::NewMediaItemCast {
            media_item_id: item_id.clone(),
            person_id: actor.id,
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit cast");
    let genre = test_support::seed_genre(&db.handle, "Action").await;
    test_support::tag_genre(
        &db.handle,
        &crate::models::NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: genre.id,
            created_at: t,
        },
    )
    .await
    .expect("tag genre");

    // A trailer RESTRICTs on the item, so the delete handler clears it before
    // removing the item (otherwise the FK blocks it).
    db.handle
        .insert(
            crate::write_actor::WritePriority::Low,
            crate::write_actor::TableName::MediaItemTrailers,
            vec![
                "id",
                "media_item_id",
                "provider",
                "provider_key",
                "name",
                "url",
                "created_at",
                "updated_at",
            ],
            vec![
                crate::write_actor::SqlValue::text(crate::TrailerId::new().to_string()),
                crate::write_actor::SqlValue::text(item_id.to_string()),
                crate::write_actor::SqlValue::text("tmdb"),
                crate::write_actor::SqlValue::text("vid-1"),
                crate::write_actor::SqlValue::text("Trailer"),
                crate::write_actor::SqlValue::text("https://example.com/t.mp4"),
                crate::write_actor::SqlValue::integer(t),
                crate::write_actor::SqlValue::integer(t),
            ],
        )
        .await
        .expect("insert media-item trailer");

    delete_cascade(&db.handle, lib.id.clone())
        .await
        .expect("cascade delete should succeed");

    let err = find_by_id(&db.pool, lib.id.clone())
        .await
        .expect_err("library gone");
    assert!(matches!(&err, ModelError::LibraryNotFound(_)));

    let item_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM media_items")
        .fetch_one(&db.pool)
        .await
        .expect("count items");
    assert_eq!(item_rows.0, 0, "media_items should be empty");

    let meta_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM media_metadata")
        .fetch_one(&db.pool)
        .await
        .expect("count metadata");
    assert_eq!(meta_rows.0, 0, "media_metadata should be empty");

    let override_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM metadata_overrides")
        .fetch_one(&db.pool)
        .await
        .expect("count overrides");
    assert_eq!(override_rows.0, 0, "metadata_overrides should be empty");

    let favorite_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM user_favorites")
        .fetch_one(&db.pool)
        .await
        .expect("count favorites");
    assert_eq!(favorite_rows.0, 0, "user_favorites should be empty");

    let token_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM share_tokens")
        .fetch_one(&db.pool)
        .await
        .expect("count tokens");
    assert_eq!(token_rows.0, 0, "share_tokens should be empty");

    let state_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM playback_state")
        .fetch_one(&db.pool)
        .await
        .expect("count playback states");
    assert_eq!(state_rows.0, 0, "playback_state should cascade away");

    let cast_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM media_item_cast")
        .fetch_one(&db.pool)
        .await
        .expect("count cast");
    assert_eq!(cast_rows.0, 0, "media_item_cast should cascade away");

    let genre_tag_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM media_item_genres")
        .fetch_one(&db.pool)
        .await
        .expect("count genre tags");
    assert_eq!(genre_tag_rows.0, 0, "media_item_genres should cascade away");

    let trailer_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM media_item_trailers")
        .fetch_one(&db.pool)
        .await
        .expect("count media-item trailers");
    assert_eq!(trailer_rows.0, 0, "media_item_trailers should be cleared");
}

#[tokio::test]
async fn count_returns_zero_on_empty_database() {
    let pool = test_support::test_pool().await;
    let cnt = count(&pool).await.expect("count");
    assert_eq!(cnt, 0);
}

#[tokio::test]
async fn count_returns_nonzero_after_inserts() {
    let db = test_support::test_db().await;

    test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;
    test_support::seed_library(&db.handle, "Books", LibraryType::Other, "/media/books").await;

    let cnt = count(&db.pool).await.expect("count");
    assert_eq!(cnt, 2);
}

#[tokio::test]
async fn language_persists_and_can_be_cleared() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let now = crate::util::now_secs().expect("now");
    let inserted = crate::models::library::insert(
        &db.handle,
        &NewLibrary {
            name: "Arabic TV".into(),
            r#type: crate::models::LibraryType::Tv,
            path: "".into(),
            trickplay_enabled: true,
            language: Some("ar".into()),
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("insert");
    assert_eq!(inserted.language.as_deref(), Some("ar"));
    let fetched = find_by_id(&pool, inserted.id.clone()).await.expect("find");
    assert_eq!(fetched.language.as_deref(), Some("ar"));

    let updated = update(
        &pool,
        &db.handle,
        &UpdateLibrary {
            id: inserted.id.clone(),
            name: inserted.name.clone(),
            r#type: inserted.r#type,
            path: None,
            trickplay_enabled: None,
            language: Some(None),
        },
    )
    .await
    .expect("update");
    assert_eq!(updated.language, None);
}
