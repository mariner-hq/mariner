use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// A manual override layered on top of provider-sourced metadata.
/// This preserves the original provider values (in `media_metadata`) intact.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MetadataOverride {
    pub id: i64,
    pub media_item_id: i64,
    pub field_name: String,
    pub override_value: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new metadata override row.
#[derive(Debug, Clone)]
pub struct NewMetadataOverride {
    pub media_item_id: i64,
    pub field_name: String,
    pub override_value: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Insert a new metadata override row and return the full row with its generated id.
pub async fn insert(
    pool: &SqlitePool,
    new: &NewMetadataOverride,
) -> Result<MetadataOverride, ModelError> {
    sqlx::query_as::<_, MetadataOverride>(
        "INSERT INTO metadata_overrides (media_item_id, field_name, override_value, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         RETURNING id, media_item_id, field_name, override_value, created_at, updated_at",
    )
    .bind(new.media_item_id)
    .bind(&new.field_name)
    .bind(&new.override_value)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a metadata override by media item id and field name.
pub async fn find_by_media_item_id_and_field(
    pool: &SqlitePool,
    media_item_id: i64,
    field_name: &str,
) -> Result<MetadataOverride, ModelError> {
    sqlx::query_as::<_, MetadataOverride>(
        "SELECT id, media_item_id, field_name, override_value, created_at, updated_at \
         FROM metadata_overrides \
         WHERE media_item_id = ?1 AND field_name = ?2",
    )
    .bind(media_item_id)
    .bind(field_name)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| {
        ModelError::MetadataOverrideNotFound(format!("{field_name} for media item {media_item_id}"))
    })
}

/// Find all metadata overrides for a given media item.
pub async fn find_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: i64,
) -> Result<Vec<MetadataOverride>, ModelError> {
    sqlx::query_as::<_, MetadataOverride>(
        "SELECT id, media_item_id, field_name, override_value, created_at, updated_at \
         FROM metadata_overrides WHERE media_item_id = ?1",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Update the override value for an existing metadata override row.
///
/// Returns `MetadataOverrideNotFound` if no override exists for the given
/// `media_item_id` and `field_name`.
pub async fn update(
    pool: &SqlitePool,
    media_item_id: i64,
    field_name: &str,
    override_value: &str,
) -> Result<MetadataOverride, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let result = sqlx::query(
        "UPDATE metadata_overrides SET override_value = ?1, updated_at = ?2 \
         WHERE media_item_id = ?3 AND field_name = ?4",
    )
    .bind(override_value)
    .bind(now)
    .bind(media_item_id)
    .bind(field_name)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MetadataOverrideNotFound(format!(
            "{field_name} for media item {media_item_id}"
        )));
    }

    find_by_media_item_id_and_field(pool, media_item_id, field_name).await
}

/// Delete a metadata override row. Idempotent — returns `Ok(())` even if
/// the row does not exist.
pub async fn delete(
    pool: &SqlitePool,
    media_item_id: i64,
    field_name: &str,
) -> Result<(), ModelError> {
    sqlx::query(
        "DELETE FROM metadata_overrides \
         WHERE media_item_id = ?1 AND field_name = ?2",
    )
    .bind(media_item_id)
    .bind(field_name)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{library, media_item, LibraryType, NewLibrary, NewMediaItem};
    use crate::test_support;

    /// Helper: create a library + media item so we have a valid
    /// `media_item_id` to use in override tests.
    async fn seed_media_item(pool: &SqlitePool) -> i64 {
        let t = test_support::now_secs();
        let lib = library::insert(
            pool,
            &NewLibrary {
                name: "Test Library".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let item = media_item::insert(
            pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/test/media.mkv".to_owned(),
                size: 1_000_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert media item");

        item.id
    }

    // ── insert ────────────────────────────────────────────────

    #[tokio::test]
    async fn insert_and_find_override_by_media_item_id() {
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;
        let t = test_support::now_secs();

        let ov = insert(
            &pool,
            &NewMetadataOverride {
                media_item_id,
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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;
        let t = test_support::now_secs();

        insert(
            &pool,
            &NewMetadataOverride {
                media_item_id,
                field_name: "title".to_owned(),
                override_value: "First".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("first insert should succeed");

        let err = insert(
            &pool,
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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        let all = find_by_media_item_id(&pool, media_item_id)
            .await
            .expect("find overrides should succeed even with no rows");

        assert!(all.is_empty(), "expected empty vec when no overrides exist");
    }

    // ── find_by_media_item_id_and_field ──────────────────────

    #[tokio::test]
    async fn find_override_by_media_item_id_and_field_happy() {
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;
        let t = test_support::now_secs();

        insert(
            &pool,
            &NewMetadataOverride {
                media_item_id,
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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;
        let t = test_support::now_secs();

        insert(
            &pool,
            &NewMetadataOverride {
                media_item_id,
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

        let updated = update(&pool, media_item_id, "title", "Updated Title")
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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        let err = update(&pool, media_item_id, "nonexistent", "any value")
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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;
        let t = test_support::now_secs();

        insert(
            &pool,
            &NewMetadataOverride {
                media_item_id,
                field_name: "title".to_owned(),
                override_value: "To Be Deleted".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert override");

        delete(&pool, media_item_id, "title")
            .await
            .expect("delete should succeed");

        let all = find_by_media_item_id(&pool, media_item_id)
            .await
            .expect("find overrides after delete");

        assert!(all.is_empty(), "expected no overrides after delete");
    }

    #[tokio::test]
    async fn delete_override_nonexistent() {
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        // Idempotent — deleting a nonexistent override should succeed.
        delete(&pool, media_item_id, "nonexistent")
            .await
            .expect("delete of nonexistent override should be idempotent");
    }
}
