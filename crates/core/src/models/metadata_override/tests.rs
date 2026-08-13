use crate::models::error::ModelError;
use crate::write_actor::WriteActorHandle;

use super::*;
use crate::domain::ItemId;
use crate::models::{media_item, media_metadata, LibraryType, NewMediaItem, NewMediaMetadata};
use crate::test_support;

/// Helper: create a library + media item so we have a valid
/// `media_item_id` to use in override tests.
async fn seed_media_item(handle: &WriteActorHandle) -> ItemId {
    let lib = test_support::seed_library(handle, "Test Library", LibraryType::Movie, "").await;
    let t = lib.created_at;

    let item = media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/test/media.mkv".to_owned())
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

    item.id
}

// ── insert ────────────────────────────────────────────────

#[tokio::test]
async fn insert_and_find_override_by_media_item_id() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;
    let t = test_support::now_secs();

    let ov = insert(
        &db.handle,
        &NewMetadataOverride {
            media_item_id: media_item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "Edited Title".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert override");

    assert_eq!(ov.field_name, "title");
    assert_eq!(ov.override_value, "Edited Title");

    let all = find_by_media_item_id(&pool, media_item_id)
        .await
        .expect("find overrides");

    assert_eq!(all.len(), 1);
    assert_eq!(all[0].field_name, "title");
}

#[tokio::test]
async fn duplicate_field_name_rejected() {
    let db = test_support::test_db().await;
    let media_item_id = seed_media_item(&db.handle).await;
    let t = test_support::now_secs();

    insert(
        &db.handle,
        &NewMetadataOverride {
            media_item_id: media_item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "First".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("first insert should succeed");

    let err = insert(
        &db.handle,
        &NewMetadataOverride {
            media_item_id,
            field_name: "title".to_owned(),
            override_value: "Second".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect_err("duplicate field_name for same media_item should fail");

    assert!(
        matches!(err, ModelError::DatabaseError(ref msg) if msg.contains("UNIQUE")),
        "expected DatabaseError with UNIQUE violation, got {err:?}"
    );
}

// ── find_by_media_item_id ────────────────────────────────

#[tokio::test]
async fn find_by_media_item_id_returns_empty_when_no_overrides() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;

    let all = find_by_media_item_id(&pool, media_item_id)
        .await
        .expect("find overrides should succeed even with no rows");

    assert!(all.is_empty(), "expected empty vec when no overrides exist");
}

// ── find_by_media_item_id_and_field ──────────────────────

#[tokio::test]
async fn find_override_by_media_item_id_and_field_happy() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;
    let t = test_support::now_secs();

    insert(
        &db.handle,
        &NewMetadataOverride {
            media_item_id: media_item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "Custom Title".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert override");

    let ov = find_by_media_item_id_and_field(&pool, media_item_id, "title")
        .await
        .expect("should find the override by field name");

    assert_eq!(ov.field_name, "title");
    assert_eq!(ov.override_value, "Custom Title");
}

#[tokio::test]
async fn find_override_by_media_item_id_and_field_nonexistent() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;

    let err = find_by_media_item_id_and_field(&pool, media_item_id, "nonexistent")
        .await
        .expect_err("should return error for nonexistent field");

    assert!(
        matches!(err, ModelError::MetadataOverrideNotFound(_)),
        "expected MetadataOverrideNotFound, got {err:?}"
    );
}

// ── update ───────────────────────────────────────────────

#[tokio::test]
async fn update_override_happy() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;
    let t = test_support::now_secs();

    insert(
        &db.handle,
        &NewMetadataOverride {
            media_item_id: media_item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "Original Title".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert override");

    // Sleep so updated_at advances.
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;

    let updated = update(
        &db.handle,
        &pool,
        &UpdateOverrideParams {
            media_item_id,
            field_name: "title".to_owned(),
            override_value: "Updated Title".to_owned(),
        },
    )
    .await
    .expect("update should succeed");

    assert_eq!(updated.field_name, "title");
    assert_eq!(updated.override_value, "Updated Title");
    assert!(
        updated.updated_at > t,
        "updated_at should be bumped on override update"
    );
}

#[tokio::test]
async fn update_override_nonexistent() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;

    let err = update(
        &db.handle,
        &pool,
        &UpdateOverrideParams {
            media_item_id,
            field_name: "nonexistent".to_owned(),
            override_value: "any value".to_owned(),
        },
    )
    .await
    .expect_err("update should fail for nonexistent override");

    assert!(
        matches!(err, ModelError::MetadataOverrideNotFound(_)),
        "expected MetadataOverrideNotFound, got {err:?}"
    );
}

// ── delete ───────────────────────────────────────────────

#[tokio::test]
async fn delete_override_happy() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;
    let t = test_support::now_secs();

    insert(
        &db.handle,
        &NewMetadataOverride {
            media_item_id: media_item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "To Be Deleted".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert override");

    delete(&db.handle, media_item_id.clone(), "title")
        .await
        .expect("delete should succeed");

    let all = find_by_media_item_id(&pool, media_item_id)
        .await
        .expect("find overrides after delete");

    assert!(all.is_empty(), "expected no overrides after delete");
}

#[tokio::test]
async fn delete_override_nonexistent() {
    let db = test_support::test_db().await;
    let media_item_id = seed_media_item(&db.handle).await;

    // Idempotent — deleting a nonexistent override should succeed.
    delete(&db.handle, media_item_id, "nonexistent")
        .await
        .expect("delete of nonexistent override should be idempotent");
}

// ── helpers for effective-metadata tests ─────────────────────

/// Helper: insert a library + media item + media_metadata row.
/// Returns (media_item_id, media_metadata).
async fn seed_media_item_with_metadata(
    handle: &WriteActorHandle,
    _pool: &sqlx::SqlitePool,
) -> (ItemId, media_metadata::MediaMetadata) {
    let media_item_id = seed_media_item(handle).await;
    let t = test_support::now_secs();

    let meta = test_support::insert_media_metadata(
        handle,
        &NewMediaMetadata::builder()
            .media_item_id(media_item_id.clone())
            .title("Original Title".to_owned())
            .year(Some(2020))
            .runtime(Some(148))
            .overview(Some("Original overview.".to_owned()))
            .poster_url(Some("http://example.com/poster.jpg".to_owned()))
            .provider_id(Some("tmdb-123".to_owned()))
            .provider(Some("tmdb".to_owned()))
            .release_date(Some("2020-06-15".to_owned()))
            .vote_average(Some(7.5))
            .vote_count(Some(1000))
            .content_rating(Some("PG-13".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert media_metadata");

    (media_item_id, meta)
}

// ── apply_override ────────────────────────────────────────────

#[tokio::test]
async fn apply_override_inserts_new_override() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;

    let ov = apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id: media_item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "Manual Title".to_owned(),
        },
    )
    .await
    .expect("apply_override should insert new override");

    assert_eq!(ov.field_name, "title");
    assert_eq!(ov.override_value, "Manual Title");

    let found = find_by_media_item_id_and_field(&pool, media_item_id, "title")
        .await
        .expect("should find the inserted override");
    assert_eq!(found.override_value, "Manual Title");
}

#[tokio::test]
async fn apply_override_updates_existing_override() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;
    let t = test_support::now_secs();

    // Insert initial override.
    insert(
        &db.handle,
        &NewMetadataOverride {
            media_item_id: media_item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "Original Override".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert initial override");

    tokio::time::sleep(std::time::Duration::from_secs(1)).await;

    // Apply override again — should update, not insert.
    let ov = apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id,
            field_name: "title".to_owned(),
            override_value: "Updated Override".to_owned(),
        },
    )
    .await
    .expect("apply_override should update existing override");

    assert_eq!(ov.override_value, "Updated Override");
    assert!(ov.updated_at > t, "updated_at should be bumped on update");
}

#[tokio::test]
async fn apply_override_rejects_invalid_field_name() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;

    let err = apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id,
            field_name: "invalid_field".to_owned(),
            override_value: "value".to_owned(),
        },
    )
    .await
    .expect_err("should reject invalid field name");

    assert!(
        matches!(err, ModelError::InvalidFieldName(ref name) if name == "invalid_field"),
        "expected InvalidFieldName, got {err:?}"
    );
}

// ── clear_override ───────────────────────────────────────────

#[tokio::test]
async fn clear_override_removes_override_and_reverts_to_provider_value() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (media_item_id, _) = seed_media_item_with_metadata(&db.handle, &pool).await;
    let t = test_support::now_secs();

    // Insert an override.
    insert(
        &db.handle,
        &NewMetadataOverride {
            media_item_id: media_item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "Overridden Title".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert override");

    // Verify override is present.
    let found = find_by_media_item_id_and_field(&pool, media_item_id.clone(), "title")
        .await
        .expect("should find override");
    assert_eq!(found.override_value, "Overridden Title");

    // Clear the override.
    clear_override(&db.handle, media_item_id.clone(), "title")
        .await
        .expect("clear_override should succeed");

    // Verify override is gone.
    let err = find_by_media_item_id_and_field(&pool, media_item_id, "title")
        .await
        .expect_err("override should no longer exist");
    assert!(
        matches!(err, ModelError::MetadataOverrideNotFound(_)),
        "expected MetadataOverrideNotFound, got {err:?}"
    );
}

#[tokio::test]
async fn clear_override_is_idempotent() {
    let db = test_support::test_db().await;
    let media_item_id = seed_media_item(&db.handle).await;

    // Clearing a nonexistent override should succeed.
    clear_override(&db.handle, media_item_id, "title")
        .await
        .expect("clear_override on nonexistent override should be idempotent");
}

#[tokio::test]
async fn clear_override_rejects_invalid_field_name() {
    let db = test_support::test_db().await;
    let media_item_id = seed_media_item(&db.handle).await;

    let err = clear_override(&db.handle, media_item_id, "nonexistent_field")
        .await
        .expect_err("should reject invalid field name");

    assert!(
        matches!(err, ModelError::InvalidFieldName(ref name) if name == "nonexistent_field"),
        "expected InvalidFieldName, got {err:?}"
    );
}

// ── effective_metadata ───────────────────────────────────────

#[tokio::test]
async fn apply_override_changes_effective_value() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (media_item_id, _) = seed_media_item_with_metadata(&db.handle, &pool).await;

    // Override the title.
    apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id: media_item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "Overridden Title".to_owned(),
        },
    )
    .await
    .expect("apply title override");

    // Override the year.
    apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id: media_item_id.clone(),
            field_name: "year".to_owned(),
            override_value: "1999".to_owned(),
        },
    )
    .await
    .expect("apply year override");

    let effective = effective_metadata(&pool, media_item_id)
        .await
        .expect("effective_metadata should succeed")
        .expect("should have metadata");

    assert_eq!(
        effective.title, "Overridden Title",
        "title should be overridden"
    );
    assert_eq!(effective.year, Some(1999), "year should be overridden");
    assert!(
        effective.has_overrides,
        "should report has_overrides = true"
    );
}

#[tokio::test]
async fn effective_metadata_with_no_overrides_equals_provider_data() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (media_item_id, meta) = seed_media_item_with_metadata(&db.handle, &pool).await;

    let effective = effective_metadata(&pool, media_item_id)
        .await
        .expect("effective_metadata should succeed")
        .expect("should have metadata");

    assert_eq!(effective.title, meta.title, "title should match provider");
    assert_eq!(effective.year, meta.year, "year should match provider");
    assert_eq!(
        effective.runtime, meta.runtime,
        "runtime should match provider"
    );
    assert_eq!(
        effective.overview, meta.overview,
        "overview should match provider"
    );
    assert_eq!(
        effective.poster_url, meta.poster_url,
        "poster_url should match provider"
    );
    assert_eq!(
        effective.provider_id, meta.provider_id,
        "provider_id should pass through"
    );
    assert_eq!(
        effective.provider, meta.provider,
        "provider should pass through"
    );
    assert_eq!(
        effective.release_date, meta.release_date,
        "release_date should pass through"
    );
    assert_eq!(
        effective.vote_average, meta.vote_average,
        "vote_average should pass through"
    );
    assert_eq!(
        effective.vote_count, meta.vote_count,
        "vote_count should pass through"
    );
    assert_eq!(
        effective.content_rating, meta.content_rating,
        "content_rating should pass through"
    );
    assert!(
        !effective.has_overrides,
        "should report has_overrides = false"
    );
}

#[tokio::test]
async fn clear_override_reverts_to_provider_value() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (media_item_id, meta) = seed_media_item_with_metadata(&db.handle, &pool).await;

    // Override the title.
    apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id: media_item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "Temporary Title".to_owned(),
        },
    )
    .await
    .expect("apply title override");

    // Verify override is active.
    let before = effective_metadata(&pool, media_item_id.clone())
        .await
        .expect("effective_metadata should succeed")
        .expect("should have metadata");
    assert_eq!(
        before.title, "Temporary Title",
        "title should be overridden"
    );

    // Clear the override.
    clear_override(&db.handle, media_item_id.clone(), "title")
        .await
        .expect("clear_override should succeed");

    // Verify it reverts to provider value.
    let after = effective_metadata(&pool, media_item_id)
        .await
        .expect("effective_metadata should succeed")
        .expect("should have metadata");
    assert_eq!(
        after.title, meta.title,
        "title should revert to provider value"
    );
    assert!(
        !after.has_overrides,
        "should report has_overrides = false after clearing"
    );
}

#[tokio::test]
async fn effective_metadata_returns_none_when_no_metadata_row() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;

    // No media_metadata row exists — just a media item.
    let result = effective_metadata(&pool, media_item_id)
        .await
        .expect("effective_metadata should succeed");

    assert!(result.is_none(), "should return None when no metadata row");
}

#[tokio::test]
async fn effective_metadata_layers_only_specified_fields() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (media_item_id, meta) = seed_media_item_with_metadata(&db.handle, &pool).await;

    // Override only title and poster_url — leave year, runtime, overview alone.
    apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id: media_item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "New Title".to_owned(),
        },
    )
    .await
    .expect("apply title override");
    apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id: media_item_id.clone(),
            field_name: "poster_url".to_owned(),
            override_value: "http://new-poster.jpg".to_owned(),
        },
    )
    .await
    .expect("apply poster_url override");

    let effective = effective_metadata(&pool, media_item_id)
        .await
        .expect("effective_metadata should succeed")
        .expect("should have metadata");

    assert_eq!(effective.title, "New Title", "title should be overridden");
    assert_eq!(
        effective.poster_url.as_deref(),
        Some("http://new-poster.jpg"),
        "poster_url should be overridden"
    );
    assert_eq!(effective.year, meta.year, "year should come from provider");
    assert_eq!(
        effective.runtime, meta.runtime,
        "runtime should come from provider"
    );
    assert_eq!(
        effective.overview, meta.overview,
        "overview should come from provider"
    );
    assert_eq!(
        effective.content_rating, meta.content_rating,
        "content_rating should come from provider (not overridable)"
    );
    assert!(
        effective.has_overrides,
        "should report has_overrides = true"
    );
}

// ── validate_field_name ──────────────────────────────────────

#[tokio::test]
async fn invalid_field_name_is_rejected() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;

    let err = apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id,
            field_name: "not_a_field".to_owned(),
            override_value: "value".to_owned(),
        },
    )
    .await
    .expect_err("should reject invalid field name");

    assert!(
        matches!(err, ModelError::InvalidFieldName(ref name) if name == "not_a_field"),
        "expected InvalidFieldName, got {err:?}"
    );
}

#[tokio::test]
async fn all_override_fields_are_accepted_and_survive_roundtrip() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (media_item_id, _) = seed_media_item_with_metadata(&db.handle, &pool).await;

    // Apply every override field with a type-appropriate value.
    let values: &[(&str, &str)] = &[
        ("title", "Custom Title"),
        ("year", "1999"),
        ("overview", "Custom overview text."),
        ("runtime", "120"),
        ("poster_url", "http://example.com/custom-poster.jpg"),
    ];

    for (field, value) in values {
        apply_override(
            &db.handle,
            &pool,
            &ApplyOverride {
                media_item_id: media_item_id.clone(),
                field_name: field.to_string(),
                override_value: value.to_string(),
            },
        )
        .await
        .unwrap_or_else(|e| panic!("field '{field}' should be accepted, got {e:?}"));
    }

    let all = find_by_media_item_id(&pool, media_item_id.clone())
        .await
        .expect("find overrides");
    assert_eq!(
        all.len(),
        OVERRIDE_FIELDS.len(),
        "all fields should have overrides"
    );

    // Verify the effective metadata round-trip — every override value
    // appears in the effective output, not silently discarded.
    let effective = effective_metadata(&pool, media_item_id)
        .await
        .expect("effective_metadata should succeed")
        .expect("should have metadata");

    assert_eq!(
        effective.title, "Custom Title",
        "title override should round-trip"
    );
    assert_eq!(
        effective.year,
        Some(1999),
        "year override should round-trip"
    );
    assert_eq!(
        effective.overview.as_deref(),
        Some("Custom overview text."),
        "overview override should round-trip"
    );
    assert_eq!(
        effective.runtime,
        Some(120),
        "runtime override should round-trip"
    );
    assert_eq!(
        effective.poster_url.as_deref(),
        Some("http://example.com/custom-poster.jpg"),
        "poster_url override should round-trip"
    );
    assert!(
        effective.has_overrides,
        "should report has_overrides = true"
    );
}

// ── validate_override_value (invalid values) ──────────────────

#[tokio::test]
async fn apply_override_rejects_non_numeric_year() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;

    let err = apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id,
            field_name: "year".to_owned(),
            override_value: "not-a-number".to_owned(),
        },
    )
    .await
    .expect_err("non-numeric year should be rejected");

    match err {
        ModelError::InvalidFieldValue {
            ref field_name,
            ref message,
        } => {
            assert_eq!(field_name, "year");
            assert!(
                message.contains("integer"),
                "message should mention expected integer type, got: {message}"
            );
            assert!(
                message.contains("not-a-number"),
                "message should include the rejected value"
            );
        }
        other => panic!("expected InvalidFieldValue, got {other:?}"),
    }
}

#[tokio::test]
async fn apply_override_rejects_non_numeric_runtime() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;

    let err = apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id,
            field_name: "runtime".to_owned(),
            override_value: "abc".to_owned(),
        },
    )
    .await
    .expect_err("non-numeric runtime should be rejected");

    match err {
        ModelError::InvalidFieldValue {
            ref field_name,
            ref message,
        } => {
            assert_eq!(field_name, "runtime");
            assert!(
                message.contains("integer"),
                "message should mention expected integer type"
            );
            assert!(
                message.contains("abc"),
                "message should include the rejected value"
            );
        }
        other => panic!("expected InvalidFieldValue, got {other:?}"),
    }
}

#[tokio::test]
async fn apply_override_rejects_empty_value() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;

    let err = apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id,
            field_name: "title".to_owned(),
            override_value: "".to_owned(),
        },
    )
    .await
    .expect_err("empty value should be rejected");

    match err {
        ModelError::InvalidFieldValue {
            ref field_name,
            ref message,
        } => {
            assert_eq!(field_name, "title");
            assert!(
                message.contains("empty"),
                "message should mention empty, got: {message}"
            );
        }
        other => panic!("expected InvalidFieldValue, got {other:?}"),
    }
}

#[tokio::test]
async fn apply_override_accepts_valid_numeric_values() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let media_item_id = seed_media_item(&db.handle).await;

    // Valid numeric strings should be accepted.
    apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id: media_item_id.clone(),
            field_name: "year".to_owned(),
            override_value: "1999".to_owned(),
        },
    )
    .await
    .expect("valid year should be accepted");
    apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id: media_item_id.clone(),
            field_name: "runtime".to_owned(),
            override_value: "0".to_owned(),
        },
    )
    .await
    .expect("runtime=0 should be accepted");
    apply_override(
        &db.handle,
        &pool,
        &ApplyOverride {
            media_item_id,
            field_name: "runtime".to_owned(),
            override_value: "-1".to_owned(),
        },
    )
    .await
    .unwrap_or_else(|e| {
        // Negative runtime is technically parseable, so the system
        // accepts it. If this should be rejected later, add a separate
        // range-checking pass.
        panic!("should accept parseable integers, got {e:?}")
    });
}

// ------------------------------------------------------------------
// EffectiveMetadata::builder (ADR-026)
// ------------------------------------------------------------------

#[test]
fn effective_metadata_builder_rejects_empty_title() {
    let err = EffectiveMetadata::builder()
        .media_item_id(ItemId::new())
        .title("")
        .build()
        .expect_err("empty title must be rejected");
    assert!(matches!(err, ModelError::InvalidModel(_)));
}

#[test]
fn effective_metadata_builder_requires_media_item_id() {
    let err = EffectiveMetadata::builder()
        .title("Example Title")
        .build()
        .expect_err("missing media_item_id must be rejected");
    assert!(matches!(err, ModelError::InvalidModel(_)));
}

#[test]
fn effective_metadata_builder_builds_valid_value() {
    let item_id = ItemId::new();
    let effective = EffectiveMetadata::builder()
        .media_item_id(item_id.clone())
        .title("Example Title")
        .year(Some(2010))
        .provider(Some("tmdb".to_owned()))
        .has_overrides(true)
        .build()
        .expect("valid effective metadata");

    assert_eq!(effective.media_item_id, item_id);
    assert_eq!(effective.title, "Example Title");
    assert_eq!(effective.year, Some(2010));
    assert_eq!(effective.provider.as_deref(), Some("tmdb"));
    assert!(effective.has_overrides);
}
