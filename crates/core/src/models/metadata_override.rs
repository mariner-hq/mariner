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

/// Parameters for finding a metadata override by media item and field.
#[derive(Debug, Clone)]
pub struct FindOverride {
    pub media_item_id: i64,
    pub field_name: String,
}

/// Find a metadata override by media item id and field name.
pub async fn find_by_media_item_id_and_field(
    pool: &SqlitePool,
    params: &FindOverride,
) -> Result<MetadataOverride, ModelError> {
    sqlx::query_as::<_, MetadataOverride>(
        "SELECT id, media_item_id, field_name, override_value, created_at, updated_at \
         FROM metadata_overrides \
         WHERE media_item_id = ?1 AND field_name = ?2",
    )
    .bind(params.media_item_id)
    .bind(&params.field_name)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| {
        ModelError::MetadataOverrideNotFound(format!(
            "{} for media item {}",
            params.field_name, params.media_item_id
        ))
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

/// Find all metadata overrides for the given media item IDs in a single query.
///
/// Returns an empty `Vec` when `ids` is empty — no query is executed.
pub async fn find_by_media_item_ids(
    pool: &SqlitePool,
    ids: &[i64],
) -> Result<Vec<MetadataOverride>, ModelError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut builder = sqlx::QueryBuilder::new(
        "SELECT id, media_item_id, field_name, override_value, created_at, updated_at \
         FROM metadata_overrides WHERE media_item_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in ids {
        separated.push_bind(*id);
    }
    separated.push_unseparated(")");

    builder
        .build_query_as::<MetadataOverride>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Parameters for updating a metadata override value.
#[derive(Debug, Clone)]
pub struct UpdateOverrideParams {
    pub media_item_id: i64,
    pub field_name: String,
    pub override_value: String,
}

/// Update the override value for an existing metadata override row.
///
/// Returns `MetadataOverrideNotFound` if no override exists for the given
/// `media_item_id` and `field_name`.
pub async fn update(
    pool: &SqlitePool,
    params: &UpdateOverrideParams,
) -> Result<MetadataOverride, ModelError> {
    let now = crate::util::now_secs()?;

    let result = sqlx::query(
        "UPDATE metadata_overrides SET override_value = ?1, updated_at = ?2 \
         WHERE media_item_id = ?3 AND field_name = ?4",
    )
    .bind(&params.override_value)
    .bind(now)
    .bind(params.media_item_id)
    .bind(&params.field_name)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MetadataOverrideNotFound(format!(
            "{} for media item {}",
            params.field_name, params.media_item_id
        )));
    }

    find_by_media_item_id_and_field(
        pool,
        &FindOverride {
            media_item_id: params.media_item_id,
            field_name: params.field_name.clone(),
        },
    )
    .await
}

/// The set of valid field names for manual metadata overrides.
pub const OVERRIDE_FIELDS: &[&str] = &["title", "year", "overview", "runtime", "poster_url"];

/// Validate that `field_name` is one of the supported override fields.
/// Returns `InvalidFieldName` if the field is not in the known set.
fn validate_field_name(field_name: &str) -> Result<(), ModelError> {
    if OVERRIDE_FIELDS.contains(&field_name) {
        Ok(())
    } else {
        Err(ModelError::InvalidFieldName(field_name.to_owned()))
    }
}

/// Validate that `override_value` has the correct shape for the given field.
///
/// `year` and `runtime` must parse as integers; other fields accept any
/// non-empty string.
fn validate_override_value(field_name: &str, override_value: &str) -> Result<(), ModelError> {
    if override_value.is_empty() {
        return Err(ModelError::InvalidFieldValue {
            field_name: field_name.to_owned(),
            message: "value must not be empty".to_owned(),
        });
    }

    match field_name {
        "year" | "runtime" => {
            override_value
                .parse::<i64>()
                .map_err(|_| ModelError::InvalidFieldValue {
                    field_name: field_name.to_owned(),
                    message: format!("expected an integer, got '{override_value}'"),
                })?;
        }
        _ => { /* title / overview / poster_url accept any non-empty string */ }
    }

    Ok(())
}

/// Parameters for applying a metadata override.
#[derive(Debug, Clone)]
pub struct ApplyOverride {
    pub media_item_id: i64,
    pub field_name: String,
    pub override_value: String,
}

/// Apply a manual metadata override for a single field.
///
/// If an override already exists for this `media_item_id` + `field_name`, it is
/// updated to the new value. Otherwise a new override row is inserted.
///
/// `field_name` must be one of the supported `OVERRIDE_FIELDS` or an
/// `InvalidFieldName` error is returned.
pub async fn apply_override(
    pool: &SqlitePool,
    params: &ApplyOverride,
) -> Result<MetadataOverride, ModelError> {
    validate_field_name(&params.field_name)?;
    validate_override_value(&params.field_name, &params.override_value)?;

    // Try updating an existing override first.
    match update(
        pool,
        &UpdateOverrideParams {
            media_item_id: params.media_item_id,
            field_name: params.field_name.clone(),
            override_value: params.override_value.clone(),
        },
    )
    .await
    {
        Ok(ov) => Ok(ov),
        Err(ModelError::MetadataOverrideNotFound(_)) => {
            let now = crate::util::now_secs()?;

            insert(
                pool,
                &NewMetadataOverride {
                    media_item_id: params.media_item_id,
                    field_name: params.field_name.clone(),
                    override_value: params.override_value.clone(),
                    created_at: now,
                    updated_at: now,
                },
            )
            .await
        }
        Err(e) => Err(e),
    }
}

/// Parameters for clearing a metadata override.
#[derive(Debug, Clone)]
pub struct ClearOverride {
    pub media_item_id: i64,
    pub field_name: String,
}

/// Parameters for deleting a metadata override row.
#[derive(Debug, Clone)]
pub struct DeleteOverrideParams {
    pub media_item_id: i64,
    pub field_name: String,
}

/// Clear (revert) a manual metadata override for a single field.
///
/// This deletes the override row so the effective value falls back to the
/// provider-sourced value. Idempotent — succeeds even if no override exists.
///
/// `field_name` must be one of the supported `OVERRIDE_FIELDS` or an
/// `InvalidFieldName` error is returned.
pub async fn clear_override(pool: &SqlitePool, params: &ClearOverride) -> Result<(), ModelError> {
    validate_field_name(&params.field_name)?;
    delete(
        pool,
        &DeleteOverrideParams {
            media_item_id: params.media_item_id,
            field_name: params.field_name.clone(),
        },
    )
    .await
}

/// The effective metadata for a media item — provider-sourced values with
/// manual overrides layered on top, field by field.
///
/// Only the 5 supported override fields (`title`, `year`, `runtime`, `overview`,
/// `poster_url`) can differ from the provider values. All other fields pass
/// through unchanged.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectiveMetadata {
    /// The media item this metadata belongs to.
    pub media_item_id: i64,
    /// Overridable: effective title (provider or overridden).
    pub title: String,
    /// Overridable: effective year (provider or overridden).
    pub year: Option<i64>,
    /// Overridable: effective runtime in minutes (provider or overridden).
    pub runtime: Option<i64>,
    /// Overridable: effective overview (provider or overridden).
    pub overview: Option<String>,
    /// Overridable: effective poster URL (provider or overridden).
    pub poster_url: Option<String>,
    /// Non-overridable: the external provider's item ID.
    pub provider_id: Option<String>,
    /// Non-overridable: the provider name (e.g. "tmdb", "tvdb").
    pub provider: Option<String>,
    /// Non-overridable: release date from provider.
    pub release_date: Option<String>,
    /// Non-overridable: average vote score from provider.
    pub vote_average: Option<f64>,
    /// Non-overridable: vote count from provider.
    pub vote_count: Option<i64>,
    /// Whether any manual overrides were applied (true) or the result is pure
    /// provider data (false).
    pub has_overrides: bool,
}

/// Read the effective metadata for a media item — provider values with
/// overrides layered on top.
///
/// Returns `None` when no `media_metadata` row exists for the given item.
/// Returns effective metadata with `has_overrides = false` when no overrides
/// exist, or with overrides applied when they do.
pub async fn effective_metadata(
    pool: &SqlitePool,
    media_item_id: i64,
) -> Result<Option<EffectiveMetadata>, ModelError> {
    let provider =
        crate::models::media_metadata::find_optional_by_media_item_id(pool, media_item_id).await?;

    let provider = match provider {
        Some(p) => p,
        None => return Ok(None),
    };

    let overrides = find_by_media_item_id(pool, media_item_id).await?;

    Ok(Some(build_effective(media_item_id, provider, &overrides)))
}

/// Read effective metadata for multiple media items in a single round-trip.
///
/// Fetches all `media_metadata` rows and all `metadata_overrides` for the
/// given IDs in 2 queries (not 2 × N).  Items with no metadata row are
/// omitted from the returned map.
///
/// Returns an empty `HashMap` when `ids` is empty — no queries are executed.
pub async fn effective_metadata_batch(
    pool: &SqlitePool,
    ids: &[i64],
) -> Result<std::collections::HashMap<i64, EffectiveMetadata>, ModelError> {
    if ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    let metadata_rows = crate::models::media_metadata::find_by_media_item_ids(pool, ids).await?;
    let override_rows = find_by_media_item_ids(pool, ids).await?;

    // Group overrides by media_item_id for O(1) lookup per metadata row.
    let mut overrides_by_item: std::collections::HashMap<i64, Vec<MetadataOverride>> =
        std::collections::HashMap::new();
    for ov in override_rows {
        overrides_by_item
            .entry(ov.media_item_id)
            .or_default()
            .push(ov);
    }

    let mut result = std::collections::HashMap::with_capacity(metadata_rows.len());
    for meta in metadata_rows {
        let item_id = meta.media_item_id;
        let item_overrides = overrides_by_item.remove(&item_id).unwrap_or_default();
        let effective = build_effective(item_id, meta, &item_overrides);
        result.insert(item_id, effective);
    }

    Ok(result)
}

/// Build an [`EffectiveMetadata`] from a provider metadata row and its overrides.
fn build_effective(
    media_item_id: i64,
    provider: crate::models::media_metadata::MediaMetadata,
    overrides: &[MetadataOverride],
) -> EffectiveMetadata {
    if overrides.is_empty() {
        return EffectiveMetadata {
            media_item_id,
            title: provider.title,
            year: provider.year,
            runtime: provider.runtime,
            overview: provider.overview,
            poster_url: provider.poster_url,
            provider_id: provider.provider_id,
            provider: provider.provider,
            release_date: provider.release_date,
            vote_average: provider.vote_average,
            vote_count: provider.vote_count,
            has_overrides: false,
        };
    }

    // Build a lookup: field_name -> &override_value
    let mut override_map = std::collections::HashMap::new();
    for ov in overrides {
        override_map.insert(ov.field_name.as_str(), ov.override_value.as_str());
    }

    let title = override_map
        .get("title")
        .map(|&s| s.to_owned())
        .unwrap_or(provider.title);

    let year = override_map
        .get("year")
        .and_then(|s| s.parse::<i64>().ok())
        .or(provider.year);

    let runtime = override_map
        .get("runtime")
        .and_then(|s| s.parse::<i64>().ok())
        .or(provider.runtime);

    let overview = override_map
        .get("overview")
        .map(|&s| Some(s.to_owned()))
        .unwrap_or(provider.overview);

    let poster_url = override_map
        .get("poster_url")
        .map(|&s| Some(s.to_owned()))
        .unwrap_or(provider.poster_url);

    EffectiveMetadata {
        media_item_id,
        title,
        year,
        runtime,
        overview,
        poster_url,
        provider_id: provider.provider_id,
        provider: provider.provider,
        release_date: provider.release_date,
        vote_average: provider.vote_average,
        vote_count: provider.vote_count,
        has_overrides: true,
    }
}

/// Delete a metadata override row. Idempotent — returns `Ok(())` even if
/// the row does not exist.
pub async fn delete(pool: &SqlitePool, params: &DeleteOverrideParams) -> Result<(), ModelError> {
    sqlx::query(
        "DELETE FROM metadata_overrides \
         WHERE media_item_id = ?1 AND field_name = ?2",
    )
    .bind(params.media_item_id)
    .bind(&params.field_name)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        library, media_item, media_metadata, LibraryType, NewLibrary, NewMediaItem,
        NewMediaMetadata,
    };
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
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

        let ov = find_by_media_item_id_and_field(
            &pool,
            &FindOverride {
                media_item_id,
                field_name: "title".to_owned(),
            },
        )
        .await
        .expect("should find the override by field name");

        assert_eq!(ov.field_name, "title");
        assert_eq!(ov.override_value, "Custom Title");
    }

    #[tokio::test]
    async fn find_override_by_media_item_id_and_field_nonexistent() {
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        let err = find_by_media_item_id_and_field(
            &pool,
            &FindOverride {
                media_item_id,
                field_name: "nonexistent".to_owned(),
            },
        )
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

        let updated = update(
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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        let err = update(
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

        delete(
            &pool,
            &DeleteOverrideParams {
                media_item_id,
                field_name: "title".to_owned(),
            },
        )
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
        delete(
            &pool,
            &DeleteOverrideParams {
                media_item_id,
                field_name: "nonexistent".to_owned(),
            },
        )
        .await
        .expect("delete of nonexistent override should be idempotent");
    }

    // ── helpers for effective-metadata tests ─────────────────────

    /// Helper: insert a library + media item + media_metadata row.
    /// Returns (media_item_id, media_metadata).
    async fn seed_media_item_with_metadata(
        pool: &sqlx::SqlitePool,
    ) -> (i64, media_metadata::MediaMetadata) {
        let media_item_id = seed_media_item(pool).await;
        let t = test_support::now_secs();

        let meta = media_metadata::insert(
            pool,
            &NewMediaMetadata {
                media_item_id,
                title: "Original Title".to_owned(),
                year: Some(2020),
                runtime: Some(148),
                overview: Some("Original overview.".to_owned()),
                poster_url: Some("http://example.com/poster.jpg".to_owned()),
                provider_id: Some("tmdb-123".to_owned()),
                provider: Some("tmdb".to_owned()),
                release_date: Some("2020-06-15".to_owned()),
                vote_average: Some(7.5),
                vote_count: Some(1000),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert media_metadata");

        (media_item_id, meta)
    }

    // ── apply_override ────────────────────────────────────────────

    #[tokio::test]
    async fn apply_override_inserts_new_override() {
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        let ov = apply_override(
            &pool,
            &ApplyOverride {
                media_item_id,
                field_name: "title".to_owned(),
                override_value: "Manual Title".to_owned(),
            },
        )
        .await
        .expect("apply_override should insert new override");

        assert_eq!(ov.field_name, "title");
        assert_eq!(ov.override_value, "Manual Title");

        let found = find_by_media_item_id_and_field(
            &pool,
            &FindOverride {
                media_item_id,
                field_name: "title".to_owned(),
            },
        )
        .await
        .expect("should find the inserted override");
        assert_eq!(found.override_value, "Manual Title");
    }

    #[tokio::test]
    async fn apply_override_updates_existing_override() {
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;
        let t = test_support::now_secs();

        // Insert initial override.
        insert(
            &pool,
            &NewMetadataOverride {
                media_item_id,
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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        let err = apply_override(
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
        let pool = test_support::test_pool().await;
        let (media_item_id, _) = seed_media_item_with_metadata(&pool).await;
        let t = test_support::now_secs();

        // Insert an override.
        insert(
            &pool,
            &NewMetadataOverride {
                media_item_id,
                field_name: "title".to_owned(),
                override_value: "Overridden Title".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert override");

        // Verify override is present.
        let found = find_by_media_item_id_and_field(
            &pool,
            &FindOverride {
                media_item_id,
                field_name: "title".to_owned(),
            },
        )
        .await
        .expect("should find override");
        assert_eq!(found.override_value, "Overridden Title");

        // Clear the override.
        clear_override(
            &pool,
            &ClearOverride {
                media_item_id,
                field_name: "title".to_owned(),
            },
        )
        .await
        .expect("clear_override should succeed");

        // Verify override is gone.
        let err = find_by_media_item_id_and_field(
            &pool,
            &FindOverride {
                media_item_id,
                field_name: "title".to_owned(),
            },
        )
        .await
        .expect_err("override should no longer exist");
        assert!(
            matches!(err, ModelError::MetadataOverrideNotFound(_)),
            "expected MetadataOverrideNotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn clear_override_is_idempotent() {
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        // Clearing a nonexistent override should succeed.
        clear_override(
            &pool,
            &ClearOverride {
                media_item_id,
                field_name: "title".to_owned(),
            },
        )
        .await
        .expect("clear_override on nonexistent override should be idempotent");
    }

    #[tokio::test]
    async fn clear_override_rejects_invalid_field_name() {
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        let err = clear_override(
            &pool,
            &ClearOverride {
                media_item_id,
                field_name: "nonexistent_field".to_owned(),
            },
        )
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
        let pool = test_support::test_pool().await;
        let (media_item_id, _) = seed_media_item_with_metadata(&pool).await;

        // Override the title.
        apply_override(
            &pool,
            &ApplyOverride {
                media_item_id,
                field_name: "title".to_owned(),
                override_value: "Overridden Title".to_owned(),
            },
        )
        .await
        .expect("apply title override");

        // Override the year.
        apply_override(
            &pool,
            &ApplyOverride {
                media_item_id,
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
        let pool = test_support::test_pool().await;
        let (media_item_id, meta) = seed_media_item_with_metadata(&pool).await;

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
        assert!(
            !effective.has_overrides,
            "should report has_overrides = false"
        );
    }

    #[tokio::test]
    async fn clear_override_reverts_to_provider_value() {
        let pool = test_support::test_pool().await;
        let (media_item_id, meta) = seed_media_item_with_metadata(&pool).await;

        // Override the title.
        apply_override(
            &pool,
            &ApplyOverride {
                media_item_id,
                field_name: "title".to_owned(),
                override_value: "Temporary Title".to_owned(),
            },
        )
        .await
        .expect("apply title override");

        // Verify override is active.
        let before = effective_metadata(&pool, media_item_id)
            .await
            .expect("effective_metadata should succeed")
            .expect("should have metadata");
        assert_eq!(
            before.title, "Temporary Title",
            "title should be overridden"
        );

        // Clear the override.
        clear_override(
            &pool,
            &ClearOverride {
                media_item_id,
                field_name: "title".to_owned(),
            },
        )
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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        // No media_metadata row exists — just a media item.
        let result = effective_metadata(&pool, media_item_id)
            .await
            .expect("effective_metadata should succeed");

        assert!(result.is_none(), "should return None when no metadata row");
    }

    #[tokio::test]
    async fn effective_metadata_layers_only_specified_fields() {
        let pool = test_support::test_pool().await;
        let (media_item_id, meta) = seed_media_item_with_metadata(&pool).await;

        // Override only title and poster_url — leave year, runtime, overview alone.
        apply_override(
            &pool,
            &ApplyOverride {
                media_item_id,
                field_name: "title".to_owned(),
                override_value: "New Title".to_owned(),
            },
        )
        .await
        .expect("apply title override");
        apply_override(
            &pool,
            &ApplyOverride {
                media_item_id,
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
        assert!(
            effective.has_overrides,
            "should report has_overrides = true"
        );
    }

    // ── validate_field_name ──────────────────────────────────────

    #[tokio::test]
    async fn invalid_field_name_is_rejected() {
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        let err = apply_override(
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
        let pool = test_support::test_pool().await;
        let (media_item_id, _) = seed_media_item_with_metadata(&pool).await;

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
                &pool,
                &ApplyOverride {
                    media_item_id,
                    field_name: field.to_string(),
                    override_value: value.to_string(),
                },
            )
            .await
            .unwrap_or_else(|e| panic!("field '{field}' should be accepted, got {e:?}"));
        }

        let all = find_by_media_item_id(&pool, media_item_id)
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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        let err = apply_override(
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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        let err = apply_override(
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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        let err = apply_override(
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
        let pool = test_support::test_pool().await;
        let media_item_id = seed_media_item(&pool).await;

        // Valid numeric strings should be accepted.
        apply_override(
            &pool,
            &ApplyOverride {
                media_item_id,
                field_name: "year".to_owned(),
                override_value: "1999".to_owned(),
            },
        )
        .await
        .expect("valid year should be accepted");
        apply_override(
            &pool,
            &ApplyOverride {
                media_item_id,
                field_name: "runtime".to_owned(),
                override_value: "0".to_owned(),
            },
        )
        .await
        .expect("runtime=0 should be accepted");
        apply_override(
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
}
