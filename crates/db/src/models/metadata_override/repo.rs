use super::model::{
    ApplyOverride, EffectiveMetadata, MetadataOverride, NewMetadataOverride, UpdateOverrideParams,
    OVERRIDE_FIELDS,
};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{ItemId, MetadataOverrideId};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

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

/// Build an [`EffectiveMetadata`] from a provider metadata row and its overrides.
fn build_effective(
    media_item_id: ItemId,
    provider: crate::models::media_metadata::MediaMetadata,
    overrides: &[MetadataOverride],
) -> Result<EffectiveMetadata, ModelError> {
    if overrides.is_empty() {
        return EffectiveMetadata::builder()
            .media_item_id(media_item_id)
            .title(provider.title)
            .year(provider.year)
            .runtime(provider.runtime)
            .overview(provider.overview)
            .poster_url(provider.poster_url)
            .backdrop_url(provider.backdrop_url)
            .provider_id(provider.provider_id)
            .provider(provider.provider)
            .needs_review(provider.needs_review)
            .release_date(provider.release_date)
            .vote_average(provider.vote_average)
            .vote_count(provider.vote_count)
            .content_rating(provider.content_rating)
            .tagline(provider.tagline)
            .status(provider.status)
            .original_language(provider.original_language)
            .original_country(provider.original_country)
            .budget(provider.budget)
            .revenue(provider.revenue)
            .mariner_score(provider.mariner_score)
            .mariner_popularity(provider.mariner_popularity)
            .has_overrides(false)
            .build();
    }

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

    let backdrop_url = override_map
        .get("backdrop_url")
        .map(|&s| Some(s.to_owned()))
        .unwrap_or(provider.backdrop_url);

    EffectiveMetadata::builder()
        .media_item_id(media_item_id)
        .title(title)
        .year(year)
        .runtime(runtime)
        .overview(overview)
        .poster_url(poster_url)
        .backdrop_url(backdrop_url)
        .provider_id(provider.provider_id)
        .provider(provider.provider)
        .needs_review(provider.needs_review)
        .release_date(provider.release_date)
        .vote_average(provider.vote_average)
        .vote_count(provider.vote_count)
        .content_rating(provider.content_rating)
        .tagline(provider.tagline)
        .status(provider.status)
        .original_language(provider.original_language)
        .original_country(provider.original_country)
        .budget(provider.budget)
        .revenue(provider.revenue)
        .mariner_score(provider.mariner_score)
        .mariner_popularity(provider.mariner_popularity)
        .has_overrides(true)
        .build()
}

/// Insert a new metadata override row and return the full row with its generated id.
// Used by test_support and this crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewMetadataOverride,
) -> Result<MetadataOverride, ModelError> {
    let id = MetadataOverrideId::new();
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::MetadataOverrides,
            columns: vec![
                "id",
                "media_item_id",
                "field_name",
                "override_value",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(id.as_str()),
                SqlValue::text(new.media_item_id.as_str()),
                SqlValue::text(&new.field_name),
                SqlValue::text(&new.override_value),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(MetadataOverride {
        id,
        media_item_id: new.media_item_id.clone(),
        field_name: new.field_name.clone(),
        override_value: new.override_value.clone(),
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

/// Find a metadata override by media item id and field name.
pub async fn find_by_media_item_id_and_field(
    pool: &SqlitePool,
    media_item_id: ItemId,
    field_name: &str,
) -> Result<MetadataOverride, ModelError> {
    sqlx::query_as::<_, MetadataOverride>(
        "SELECT id, media_item_id, field_name, override_value, created_at, updated_at \
             FROM metadata_overrides \
             WHERE media_item_id = ?1 AND field_name = ?2",
    )
    .bind(media_item_id.clone())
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
    media_item_id: ItemId,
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
    ids: &[ItemId],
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
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");

    builder
        .build_query_as::<MetadataOverride>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Update the override value for an existing metadata override row.
///
/// Returns `MetadataOverrideNotFound` if no override exists for the given
/// `media_item_id` and `field_name`.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn update(
    write_actor: &WriteActorHandle,
    pool: &SqlitePool,
    params: &UpdateOverrideParams,
) -> Result<MetadataOverride, ModelError> {
    let now = crate::util::now_secs()?;

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::MetadataOverrides,
            set_columns: vec!["override_value", "updated_at"],
            set_values: vec![
                SqlValue::text(&params.override_value),
                SqlValue::integer(now),
            ],
            filter_columns: vec!["media_item_id", "field_name"],
            filter_values: vec![
                SqlValue::text(params.media_item_id.as_str()),
                SqlValue::text(&params.field_name),
            ],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::MetadataOverrideNotFound(format!(
            "{} for media item {}",
            params.field_name, params.media_item_id
        )));
    }

    find_by_media_item_id_and_field(pool, params.media_item_id.clone(), &params.field_name).await
}

/// Apply a manual metadata override for a single field.
///
/// If an override already exists for this `media_item_id` + `field_name`, it is
/// updated to the new value. Otherwise a new override row is inserted.
///
/// `field_name` must be one of the supported `OVERRIDE_FIELDS` or an
/// `InvalidFieldName` error is returned.
pub async fn apply_override(
    write_actor: &WriteActorHandle,
    pool: &SqlitePool,
    params: &ApplyOverride,
) -> Result<MetadataOverride, ModelError> {
    validate_field_name(&params.field_name)?;
    validate_override_value(&params.field_name, &params.override_value)?;

    let id = MetadataOverrideId::new();
    let now = crate::util::now_secs()?;

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpsert {
            table: TableName::MetadataOverrides,
            columns: vec![
                "id",
                "media_item_id",
                "field_name",
                "override_value",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(id.as_str()),
                SqlValue::text(params.media_item_id.as_str()),
                SqlValue::text(&params.field_name),
                SqlValue::text(&params.override_value),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            conflict_columns: vec!["media_item_id", "field_name"],
            update_columns: vec!["override_value", "updated_at"],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    find_by_media_item_id_and_field(pool, params.media_item_id.clone(), &params.field_name).await
}

/// Clear (revert) a manual metadata override for a single field.
///
/// This deletes the override row so the effective value falls back to the
/// provider-sourced value. Idempotent — succeeds even if no override exists.
///
/// `field_name` must be one of the supported `OVERRIDE_FIELDS` or an
/// `InvalidFieldName` error is returned.
pub async fn clear_override(
    write_actor: &WriteActorHandle,
    media_item_id: ItemId,
    field_name: &str,
) -> Result<(), ModelError> {
    validate_field_name(field_name)?;
    delete(write_actor, media_item_id, field_name).await
}

/// Build an [`EffectiveMetadata`] from overrides alone, for an item with no
/// provider row. Only a title override makes an item presentable, so only that
/// case synthesizes a value; other fields stay `None`.
fn build_effective_from_overrides_only(
    media_item_id: &ItemId,
    overrides: &[MetadataOverride],
) -> Option<Result<EffectiveMetadata, ModelError>> {
    let title = overrides
        .iter()
        .find(|ov| ov.field_name == "title")
        .map(|ov| ov.override_value.clone())?;
    Some(
        EffectiveMetadata::builder()
            .media_item_id(media_item_id.clone())
            .title(title)
            .has_overrides(true)
            .build(),
    )
}

/// Read the effective metadata for a media item — provider values with
/// overrides layered on top.
///
/// Returns `None` when no `media_metadata` row exists and no title override
/// rescues the item. A title override on a provider-less item is synthesized so
/// it is presentable (the admin-editor rescue path).
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn effective_metadata(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Option<EffectiveMetadata>, ModelError> {
    let provider =
        crate::models::media_metadata::find_optional_by_media_item_id(pool, media_item_id.clone())
            .await?;

    let overrides = find_by_media_item_id(pool, media_item_id.clone()).await?;

    let provider = match provider {
        Some(p) => p,
        None => {
            return match build_effective_from_overrides_only(&media_item_id, &overrides) {
                Some(result) => result.map(Some),
                None => Ok(None),
            };
        }
    };

    Ok(Some(build_effective(media_item_id, provider, &overrides)?))
}

/// Read effective metadata for multiple media items in a single round-trip.
///
/// Fetches all `media_metadata` rows and all `metadata_overrides` for the
/// given IDs in 2 queries (not 2 × N). Items with neither a metadata row nor a
/// title override are omitted from the returned map.
///
/// Returns an empty `HashMap` when `ids` is empty — no queries are executed.
pub async fn effective_metadata_batch(
    pool: &SqlitePool,
    ids: &[ItemId],
) -> Result<std::collections::HashMap<ItemId, EffectiveMetadata>, ModelError> {
    if ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    let metadata_rows = crate::models::media_metadata::find_by_media_item_ids(pool, ids).await?;
    let override_rows = find_by_media_item_ids(pool, ids).await?;

    // Group overrides by media_item_id for O(1) lookup per metadata row.
    let mut overrides_by_item: std::collections::HashMap<ItemId, Vec<MetadataOverride>> =
        std::collections::HashMap::new();
    for ov in override_rows {
        overrides_by_item
            .entry(ov.media_item_id.clone())
            .or_default()
            .push(ov);
    }

    let mut result = std::collections::HashMap::with_capacity(metadata_rows.len());
    for meta in metadata_rows {
        let item_id = meta.media_item_id.clone();
        let item_overrides = overrides_by_item.remove(&item_id).unwrap_or_default();
        let effective = build_effective(item_id.clone(), meta, &item_overrides)?;
        result.insert(item_id, effective);
    }

    // Provider-less items rescued by a title override.
    for (item_id, item_overrides) in overrides_by_item {
        if let Some(Ok(effective)) = build_effective_from_overrides_only(&item_id, &item_overrides)
        {
            result.insert(item_id, effective);
        }
    }

    Ok(result)
}

/// Delete a metadata override row. Idempotent — returns `Ok()` even if
/// the row does not exist.
pub async fn delete(
    write_actor: &WriteActorHandle,
    media_item_id: ItemId,
    field_name: &str,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::MetadataOverrides,
            filter_columns: vec!["media_item_id", "field_name"],
            filter_values: vec![
                SqlValue::text(media_item_id.as_str()),
                SqlValue::text(field_name),
            ],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}
