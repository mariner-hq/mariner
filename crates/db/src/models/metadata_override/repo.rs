use super::model::{
    ApplyOverride, EffectiveMetadata, MetadataOverride, NewMetadataOverride, OVERRIDE_FIELDS,
    UpdateOverrideParams,
};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{ItemId, MetadataOverrideId};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Reject any `field_name` not in [`OVERRIDE_FIELDS`].
fn validate_field_name(field_name: &str) -> Result<(), ModelError> {
    if OVERRIDE_FIELDS.contains(&field_name) {
        Ok(())
    } else {
        Err(ModelError::InvalidFieldName(field_name.to_owned()))
    }
}

/// `year` and `runtime` must parse as integers; every field must be non-empty.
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

/// Insert a new override row and return the full row with its generated id.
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
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    Ok(MetadataOverride {
        id,
        media_item_id: new.media_item_id.clone(),
        field_name: new.field_name.clone(),
        override_value: new.override_value.clone(),
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

pub async fn find_by_media_item_id_and_field(
    pool: &SqlitePool,
    media_item_id: ItemId,
    field_name: &str,
) -> Result<MetadataOverride, ModelError> {
    sqlx::query_as!(
        MetadataOverride,
        "SELECT id AS \"id!: MetadataOverrideId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                field_name AS \"field_name!: String\", \
                override_value AS \"override_value!: String\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM metadata_overrides \
         WHERE media_item_id = ?1 AND field_name = ?2",
        media_item_id.clone(),
        field_name
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)?
    .ok_or_else(|| {
        ModelError::MetadataOverrideNotFound(format!("{field_name} for media item {media_item_id}"))
    })
}

pub async fn find_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<MetadataOverride>, ModelError> {
    sqlx::query_as!(
        MetadataOverride,
        "SELECT id AS \"id!: MetadataOverrideId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                field_name AS \"field_name!: String\", \
                override_value AS \"override_value!: String\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM metadata_overrides WHERE media_item_id = ?1",
        media_item_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// Batch read for the given media item IDs; returns an empty `Vec` without
/// running a query when `ids` is empty.
pub async fn find_by_media_item_ids<'a>(
    pool: impl sqlx::Executor<'a, Database = sqlx::Sqlite>,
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
        .map_err(ModelError::from)
}

/// Update the override value for an existing row, or `MetadataOverrideNotFound`
/// if no override exists for the pair.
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
        .map_err(ModelError::from)?;
    let rows = rx
        .await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    if rows == 0 {
        return Err(ModelError::MetadataOverrideNotFound(format!(
            "{} for media item {}",
            params.field_name, params.media_item_id
        )));
    }

    find_by_media_item_id_and_field(pool, params.media_item_id.clone(), &params.field_name).await
}

/// Upsert on (media_item_id, field_name): an existing override is updated,
/// otherwise a row is inserted. `field_name` must be in `OVERRIDE_FIELDS`.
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
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    find_by_media_item_id_and_field(pool, params.media_item_id.clone(), &params.field_name).await
}

/// Clear (revert) an override so the effective value falls back to the
/// provider's. Idempotent; `field_name` must be in `OVERRIDE_FIELDS`.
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

/// Provider values with overrides layered on top; `None` when there is no
/// metadata row and no title override to rescue the item.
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

fn strip_overridden_translations(
    translations: &mut crate::models::metadata_translation::TranslationMap,
    overrides: &[MetadataOverride],
) {
    for ov in overrides {
        if matches!(ov.field_name.as_str(), "title" | "overview" | "tagline") {
            translations.remove(&ov.field_name);
        }
    }
}

/// Batched queries for all ids. Items with neither a metadata row nor a
/// title override are omitted; an empty `ids` runs no query.
pub async fn effective_metadata_batch(
    pool: &SqlitePool,
    ids: &[ItemId],
) -> Result<std::collections::HashMap<ItemId, EffectiveMetadata>, ModelError> {
    if ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    let mut conn = pool.acquire().await?;
    effective_metadata_batch_on(&mut conn, ids).await
}

/// Keep provider values, overrides and translations inside a caller's read snapshot.
pub(crate) async fn effective_metadata_batch_on(
    conn: &mut sqlx::SqliteConnection,
    ids: &[ItemId],
) -> Result<std::collections::HashMap<ItemId, EffectiveMetadata>, ModelError> {
    let metadata_rows =
        crate::models::media_metadata::find_by_media_item_ids(&mut *conn, ids).await?;
    let override_rows = find_by_media_item_ids(&mut *conn, ids).await?;
    let id_strings: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    let mut translations =
        crate::models::metadata_translation::find_for_any_ids(&mut *conn, &id_strings).await?;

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
        let mut effective = build_effective(item_id.clone(), meta, &item_overrides)?;
        let mut localized = translations
            .remove(&item_id.to_string())
            .unwrap_or_default();
        strip_overridden_translations(&mut localized, &item_overrides);
        effective.translations = localized;
        result.insert(item_id, effective);
    }

    // Provider-less items rescued by a title override.
    for (item_id, item_overrides) in overrides_by_item {
        if let Some(Ok(mut effective)) =
            build_effective_from_overrides_only(&item_id, &item_overrides)
        {
            let mut localized = translations
                .remove(&item_id.to_string())
                .unwrap_or_default();
            strip_overridden_translations(&mut localized, &item_overrides);
            effective.translations = localized;
            result.insert(item_id, effective);
        }
    }

    Ok(result)
}

/// Delete an override row; idempotent — a missing row is still `Ok`.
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
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    Ok(())
}
