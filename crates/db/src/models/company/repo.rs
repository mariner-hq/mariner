use super::model::Company;
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{CompanyId, ItemId, ShowId};
use sqlx::SqlitePool;

/// Find a company by its id.
// Not yet consumed by a service; retained for the sibling that wires the
// write path and the API surface.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_id(pool: &SqlitePool, id: CompanyId) -> Result<Company, ModelError> {
    sqlx::query_as!(
        Company,
        "SELECT id AS \"id!: CompanyId\", name AS \"name!: String\", \
                provider_id AS \"provider_id?: String\", slug AS \"slug?: String\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM companies WHERE id = ?1",
        &id
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::CompanyNotFound(id.to_string()))
}

/// List all companies ordered by name.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Company>, ModelError> {
    sqlx::query_as!(
        Company,
        "SELECT id AS \"id!: CompanyId\", name AS \"name!: String\", \
                provider_id AS \"provider_id?: String\", slug AS \"slug?: String\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM companies ORDER BY name"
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
    sqlx::query_as!(
        Company,
        "SELECT c.id AS \"id!: CompanyId\", c.name AS \"name!: String\", \
                c.provider_id AS \"provider_id?: String\", c.slug AS \"slug?: String\", \
                c.created_at AS \"created_at!: i64\", c.updated_at AS \"updated_at!: i64\" \
         FROM companies c \
         JOIN media_item_companies mic ON mic.company_id = c.id \
         WHERE mic.media_item_id = ?1 \
         ORDER BY c.name",
        media_item_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Companies attached to a show, aggregated from its episodes: the write path
/// attaches companies per episode (as genres and cast do), and there are no
/// show-level join tables. Distinct companies, ordered by name.
pub async fn find_companies_for_show(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<Company>, ModelError> {
    sqlx::query_as!(
        Company,
        "SELECT DISTINCT c.id AS \"id!: CompanyId\", c.name AS \"name!: String\", \
                c.provider_id AS \"provider_id?: String\", c.slug AS \"slug?: String\", \
                c.created_at AS \"created_at!: i64\", c.updated_at AS \"updated_at!: i64\" \
         FROM companies c \
         JOIN media_item_companies mic ON mic.company_id = c.id \
         JOIN media_items mi ON mi.id = mic.media_item_id \
         WHERE mi.season_id IN (SELECT id FROM tv_seasons WHERE show_id = ?1) \
         ORDER BY c.name",
        show_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Batch-fetch companies for multiple media items in one JOIN query, as a map
/// from `media_item_id` to companies ordered by name. Items with no companies
/// are omitted, so treat a missing key as an empty list.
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

/// Delete a company by its id; idempotent, so a missing company is still `Ok`.
///
/// Company tags cascade via `ON DELETE CASCADE`. The `provider_ids` rows are
/// cleaned up explicitly because that registry uses a polymorphic FK with no
/// SQL-level cascade.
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
