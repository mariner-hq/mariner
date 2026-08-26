use super::model::Company;
use crate::domain::{CompanyId, ItemId, ShowId};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::SqlitePool;

/// Find a company by its id.
// Not yet consumed by a service; retained for the sibling that wires the
// write path and the API surface.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_id(pool: &SqlitePool, id: CompanyId) -> Result<Company, ModelError> {
    sqlx::query_as::<_, Company>(
        "SELECT id, name, provider_id, slug, created_at, updated_at \
             FROM companies WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::CompanyNotFound(id.to_string()))
}

/// List all companies ordered by name.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Company>, ModelError> {
    sqlx::query_as::<_, Company>(
        "SELECT id, name, provider_id, slug, created_at, updated_at FROM companies ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all companies tagged to a given media item.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_companies_for_item(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<Company>, ModelError> {
    sqlx::query_as::<_, Company>(
        "SELECT c.id, c.name, c.provider_id, c.slug, c.created_at, c.updated_at \
             FROM companies c \
             JOIN media_item_companies mic ON mic.company_id = c.id \
             WHERE mic.media_item_id = ?1 \
             ORDER BY c.name",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Companies attached to a show — aggregated from its episodes (the write path
/// attaches a show's companies to each matched episode, same convention as
/// genres/cast; there are no show-level join tables). Distinct companies,
/// ordered by name.
pub async fn find_companies_for_show(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<Company>, ModelError> {
    sqlx::query_as::<_, Company>(
        "SELECT DISTINCT c.id, c.name, c.provider_id, c.slug, c.created_at, c.updated_at \
             FROM companies c \
             JOIN media_item_companies mic ON mic.company_id = c.id \
             JOIN media_items mi ON mi.id = mic.media_item_id \
             WHERE mi.season_id IN (SELECT id FROM tv_seasons WHERE show_id = ?1) \
             ORDER BY c.name",
    )
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Batch-fetch companies for multiple media items in a single JOIN query.
///
/// Returns a map from `media_item_id` → `Vec<Company>` (ordered by name).
/// Items with no companies are omitted from the map — callers should treat a
/// missing key as an empty company list.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_companies_for_items_batch(
    pool: &SqlitePool,
    media_item_ids: &[ItemId],
) -> Result<std::collections::HashMap<ItemId, Vec<Company>>, ModelError> {
    if media_item_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    use sqlx::QueryBuilder;

    let mut builder = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT mic.media_item_id, c.id, c.name, c.provider_id, c.slug, c.created_at, c.updated_at \
             FROM companies c \
             JOIN media_item_companies mic ON mic.company_id = c.id \
             WHERE mic.media_item_id IN (",
    );
    let mut separated = builder.separated(",");
    for id in media_item_ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(") ORDER BY c.name");

    #[derive(Debug, sqlx::FromRow)]
    struct CompanyJoin {
        media_item_id: ItemId,
        id: CompanyId,
        name: String,
        provider_id: Option<String>,
        slug: Option<String>,
        created_at: i64,
        updated_at: i64,
    }

    let rows = builder
        .build_query_as::<CompanyJoin>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let mut map: std::collections::HashMap<ItemId, Vec<Company>> = std::collections::HashMap::new();
    for row in rows {
        map.entry(row.media_item_id).or_default().push(Company {
            id: row.id,
            name: row.name,
            provider_id: row.provider_id,
            slug: row.slug,
            created_at: row.created_at,
            updated_at: row.updated_at,
        });
    }

    Ok(map)
}

/// Delete a company by its id.
///
/// Company tags in `media_item_companies` are cascade-deleted automatically
/// (ON DELETE CASCADE on the FK). The `companies` row itself is removed, and
/// the company's `provider_ids` rows are cleaned up through the registry
/// (polymorphic FK — no SQL-level cascade). This is idempotent — deleting a
/// nonexistent company returns `Ok(())`.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete(write_actor: &WriteActorHandle, id: CompanyId) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::Companies,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    crate::models::provider_id::delete_for_entity(
        write_actor,
        crate::models::provider_id::ProviderIdEntity::Company,
        &crate::models::provider_id::company_ref(&id),
    )
    .await?;
    Ok(())
}
