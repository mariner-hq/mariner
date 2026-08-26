use super::model::{AggregatedCast, AggregatedCrew, CastWithPerson, CrewWithPerson, Person};
use crate::domain::{ItemId, PersonId, SeasonId, ShowId};
use crate::models::error::ModelError;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::parental::ContentRestriction;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Find a person by their id.
pub async fn find_by_id(pool: &SqlitePool, id: PersonId) -> Result<Person, ModelError> {
    sqlx::query_as::<_, Person>(
        "SELECT id, name, provider_id, headshot_url, created_at, updated_at \
             FROM people WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::PersonNotFound(id.to_string()))
}

/// List all people ordered by name.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Person>, ModelError> {
    sqlx::query_as::<_, Person>(
        "SELECT id, name, provider_id, headshot_url, created_at, updated_at \
             FROM people ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// A person row paired with their total credit count (cast + crew), the row
/// shape returned by [`search_by_name_like`] and
/// [`find_paginated_by_credit_count`].
///
/// sqlx cannot derive a `(Person, i64)` tuple decode (the struct implements
/// `FromRow` but not `Decode`), so the query decodes into this and the caller
/// maps it to the public `(Person, i64)` shape.
#[derive(Debug, sqlx::FromRow)]
struct PersonWithCredits {
    id: PersonId,
    name: String,
    provider_id: Option<String>,
    headshot_url: Option<String>,
    created_at: i64,
    updated_at: i64,
    credit_count: i64,
}

impl PersonWithCredits {
    fn into_person(self) -> Person {
        Person {
            id: self.id,
            name: self.name,
            provider_id: self.provider_id,
            headshot_url: self.headshot_url,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

/// Find people whose name contains the query, each paired with their total
/// credit count (cast + crew), ordered by credits DESC then name ASC, capped —
/// the search page's people section. SQLite LIKE is case-insensitive for ASCII.
///
/// The credit count comes from correlated subqueries in the same SELECT, so the
/// cap applies to the already-ordered result (no post-query sort needed).
pub async fn search_by_name_like(
    pool: &SqlitePool,
    query: &str,
    cap: i64,
) -> Result<Vec<(Person, i64)>, ModelError> {
    let rows: Vec<PersonWithCredits> = sqlx::query_as::<_, PersonWithCredits>(
        "SELECT p.id, p.name, p.provider_id, p.headshot_url, p.created_at, p.updated_at, \
                (SELECT COUNT(*) FROM media_item_cast c WHERE c.person_id = p.id) \
              + (SELECT COUNT(*) FROM media_item_crew cr WHERE cr.person_id = p.id) \
              AS credit_count \
         FROM people p WHERE p.name LIKE '%' || ?1 || '%' \
         ORDER BY credit_count DESC, p.name ASC LIMIT ?2",
    )
    .bind(query)
    .bind(cap)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows
        .into_iter()
        .map(|row| {
            let credit_count = row.credit_count;
            (row.into_person(), credit_count)
        })
        .collect())
}

/// List people ordered by credit count (descending), then name ascending —
/// the people page's browse order. Each row carries its total credit count
/// (cast + crew) via correlated subqueries, so ordering and pagination apply
/// to the already-counted result. Mirrors `search_by_name_like`'s count
/// shape.
pub async fn find_paginated_by_credit_count(
    pool: &SqlitePool,
    offset: i64,
    limit: i64,
) -> Result<Vec<(Person, i64)>, ModelError> {
    let rows: Vec<PersonWithCredits> = sqlx::query_as::<_, PersonWithCredits>(
        "SELECT p.id, p.name, p.provider_id, p.headshot_url, p.created_at, p.updated_at, \
                (SELECT COUNT(*) FROM media_item_cast c WHERE c.person_id = p.id) \
              + (SELECT COUNT(*) FROM media_item_crew cr WHERE cr.person_id = p.id) \
              AS credit_count \
         FROM people p \
         ORDER BY credit_count DESC, p.name ASC LIMIT ?1 OFFSET ?2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows
        .into_iter()
        .map(|row| {
            let credit_count = row.credit_count;
            (row.into_person(), credit_count)
        })
        .collect())
}

/// Count every person row — the people list's pagination total.
pub async fn count_all(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) as \"count!\" FROM people")
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Find a person by name (case-sensitive exact match).
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_name(pool: &SqlitePool, name: &str) -> Result<Option<Person>, ModelError> {
    sqlx::query_as::<_, Person>(
        "SELECT id, name, provider_id, headshot_url, created_at, updated_at \
             FROM people WHERE name = ?1",
    )
    .bind(name)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find persons by exact names (case-sensitive, used after normalize_name).
/// Returns only the persons that exist — missing names are silently omitted.
///
/// Retained for tests / diagnostics; the write path reconciles people by
/// provider id (Phase 7), not by name.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_names(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    names: &[String],
) -> Result<Vec<Person>, ModelError> {
    if names.is_empty() {
        return Ok(vec![]);
    }
    use sqlx::QueryBuilder;
    let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, name, provider_id, headshot_url, created_at, updated_at FROM people WHERE name IN ("
    );
    let mut separated = qb.separated(",");
    for name in names {
        separated.push_bind(name);
    }
    separated.push_unseparated(")");
    qb.build_query_as::<Person>()
        .fetch_all(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all cast roles for a single media item, ordered by billing_order.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_cast_for_item(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<CastWithPerson>, ModelError> {
    sqlx::query_as::<_, CastWithPerson>(
        "SELECT mic.id, mic.media_item_id, mic.person_id, p.name, \
                    p.headshot_url, mic.character_name, mic.billing_order, mic.created_at \
             FROM media_item_cast mic \
             JOIN people p ON p.id = mic.person_id \
             WHERE mic.media_item_id = ?1 \
             ORDER BY mic.billing_order IS NULL, mic.billing_order ASC, mic.id ASC",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all crew roles for a single media item, ordered by job.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_crew_for_item(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<CrewWithPerson>, ModelError> {
    sqlx::query_as::<_, CrewWithPerson>(
        "SELECT micr.id, micr.media_item_id, micr.person_id, p.name, \
                    p.headshot_url, micr.job, micr.created_at \
             FROM media_item_crew micr \
             JOIN people p ON p.id = micr.person_id \
             WHERE micr.media_item_id = ?1 \
             ORDER BY micr.job, micr.id ASC",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Cast aggregated across every episode of a show — deduped by person and
/// ordered by episode-appearance count, with distinct character names
/// comma-joined. Powers the show-detail cast section: the rollup is a read-only
/// presentation of the episode credits (no show-level cast tables, ADR-067).
pub async fn find_aggregated_cast_for_show(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<AggregatedCast>, ModelError> {
    sqlx::query_as::<_, AggregatedCast>(
        "SELECT mic.person_id, p.name, p.headshot_url, \
                GROUP_CONCAT(DISTINCT mic.character_name) AS characters, \
                COUNT(*) AS appearances \
         FROM media_item_cast mic \
         JOIN media_items mi ON mi.id = mic.media_item_id \
         JOIN people p ON p.id = mic.person_id \
         WHERE mi.season_id IN (SELECT id FROM tv_seasons WHERE show_id = ?1) \
         GROUP BY mic.person_id \
         ORDER BY appearances DESC, p.name ASC",
    )
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Crew aggregated across every episode of a show — deduped by (person, job)
/// and ordered by episode-appearance count. See [`find_aggregated_cast_for_show`].
pub async fn find_aggregated_crew_for_show(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<AggregatedCrew>, ModelError> {
    sqlx::query_as::<_, AggregatedCrew>(
        "SELECT micr.person_id, p.name, p.headshot_url, micr.job, \
                COUNT(*) AS appearances \
         FROM media_item_crew micr \
         JOIN media_items mi ON mi.id = micr.media_item_id \
         JOIN people p ON p.id = micr.person_id \
         WHERE mi.season_id IN (SELECT id FROM tv_seasons WHERE show_id = ?1) \
         GROUP BY micr.person_id, micr.job \
         ORDER BY appearances DESC, p.name ASC, micr.job ASC",
    )
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Cast aggregated across every episode of one season — the season-level
/// counterpart of [`find_aggregated_cast_for_show`].
pub async fn find_aggregated_cast_for_season(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Vec<AggregatedCast>, ModelError> {
    sqlx::query_as::<_, AggregatedCast>(
        "SELECT mic.person_id, p.name, p.headshot_url, \
                GROUP_CONCAT(DISTINCT mic.character_name) AS characters, \
                COUNT(*) AS appearances \
         FROM media_item_cast mic \
         JOIN media_items mi ON mi.id = mic.media_item_id \
         JOIN people p ON p.id = mic.person_id \
         WHERE mi.season_id = ?1 \
         GROUP BY mic.person_id \
         ORDER BY appearances DESC, p.name ASC",
    )
    .bind(season_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Crew aggregated across every episode of one season — the season-level
/// counterpart of [`find_aggregated_crew_for_show`].
pub async fn find_aggregated_crew_for_season(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Vec<AggregatedCrew>, ModelError> {
    sqlx::query_as::<_, AggregatedCrew>(
        "SELECT micr.person_id, p.name, p.headshot_url, micr.job, \
                COUNT(*) AS appearances \
         FROM media_item_crew micr \
         JOIN media_items mi ON mi.id = micr.media_item_id \
         JOIN people p ON p.id = micr.person_id \
         WHERE mi.season_id = ?1 \
         GROUP BY micr.person_id, micr.job \
         ORDER BY appearances DESC, p.name ASC, micr.job ASC",
    )
    .bind(season_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Batch-fetch cast roles for multiple media items in a single JOIN query.
///
/// Returns a map from `media_item_id` → `Vec<CastWithPerson>` (ordered by
/// billing_order). Items with no cast are omitted from the map.
pub async fn find_cast_for_items_batch(
    pool: &SqlitePool,
    media_item_ids: &[ItemId],
) -> Result<std::collections::HashMap<ItemId, Vec<CastWithPerson>>, ModelError> {
    if media_item_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    use sqlx::QueryBuilder;

    let mut builder = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT mic.id, mic.media_item_id, mic.person_id, p.name, \
                    p.headshot_url, mic.character_name, mic.billing_order, mic.created_at \
             FROM media_item_cast mic \
             JOIN people p ON p.id = mic.person_id \
             WHERE mic.media_item_id IN (",
    );
    let mut separated = builder.separated(",");
    for id in media_item_ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(
        ") ORDER BY mic.billing_order IS NULL, mic.billing_order ASC, mic.id ASC",
    );

    let rows = builder
        .build_query_as::<CastWithPerson>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let mut map: std::collections::HashMap<ItemId, Vec<CastWithPerson>> =
        std::collections::HashMap::new();
    for row in rows {
        map.entry(row.media_item_id.clone()).or_default().push(row);
    }

    Ok(map)
}

/// Batch-fetch crew roles for multiple media items in a single JOIN query.
///
/// Returns a map from `media_item_id` → `Vec<CrewWithPerson>` (ordered by
/// job). Items with no crew are omitted from the map.
pub async fn find_crew_for_items_batch(
    pool: &SqlitePool,
    media_item_ids: &[ItemId],
) -> Result<std::collections::HashMap<ItemId, Vec<CrewWithPerson>>, ModelError> {
    if media_item_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    use sqlx::QueryBuilder;

    let mut builder = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT micr.id, micr.media_item_id, micr.person_id, p.name, \
                    p.headshot_url, micr.job, micr.created_at \
             FROM media_item_crew micr \
             JOIN people p ON p.id = micr.person_id \
             WHERE micr.media_item_id IN (",
    );
    let mut separated = builder.separated(",");
    for id in media_item_ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(") ORDER BY micr.job, micr.id ASC");

    let rows = builder
        .build_query_as::<CrewWithPerson>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let mut map: std::collections::HashMap<ItemId, Vec<CrewWithPerson>> =
        std::collections::HashMap::new();
    for row in rows {
        map.entry(row.media_item_id.clone()).or_default().push(row);
    }

    Ok(map)
}

/// Count total credits (cast + crew) for a single person.
pub async fn count_credits_by_person(
    pool: &SqlitePool,
    person_id: PersonId,
) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT ( \
                (SELECT COUNT(*) FROM media_item_cast WHERE person_id = ?1) + \
                (SELECT COUNT(*) FROM media_item_crew WHERE person_id = ?1) \
             ) as \"count!\"",
    )
    .bind(person_id)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(row.0)
}

/// Batch-count total credits for multiple people in a single query.
///
/// Returns a map from `person_id` → count. People with zero credits are
/// omitted from the map — callers should treat a missing key as 0.
pub async fn count_credits_by_people_batch(
    pool: &SqlitePool,
    person_ids: &[PersonId],
) -> Result<std::collections::HashMap<PersonId, i64>, ModelError> {
    if person_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    use sqlx::QueryBuilder;

    // Use a UNION ALL approach to count credits from both tables, then
    // GROUP BY person_id. This avoids two separate COUNT queries.
    let mut builder = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT person_id, COUNT(*) as \"count\" FROM ( \
             SELECT person_id FROM media_item_cast WHERE person_id IN (",
    );
    let mut separated = builder.separated(",");
    for id in person_ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(") UNION ALL ");
    builder.push(" SELECT person_id FROM media_item_crew WHERE person_id IN (");
    let mut separated2 = builder.separated(",");
    for id in person_ids {
        separated2.push_bind(id);
    }
    separated2.push_unseparated(") ) GROUP BY person_id");

    #[derive(Debug, sqlx::FromRow)]
    struct CreditCount {
        person_id: PersonId,
        count: i64,
    }

    let rows: Vec<CreditCount> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let mut map = std::collections::HashMap::new();
    for row in rows {
        map.insert(row.person_id, row.count);
    }

    Ok(map)
}

/// Count distinct media items a person is credited in (cast or crew).
///
/// `restriction` optionally excludes items whose content rating
/// exceeds the user's maximum, mirroring the person credits listing.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn count_items_by_person(
    pool: &SqlitePool,
    person_id: PersonId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder =
        QueryBuilder::<Sqlite>::new("SELECT COUNT(DISTINCT mi.id) FROM media_items mi");
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(
        " WHERE mi.id IN ( \
             SELECT media_item_id FROM media_item_cast WHERE person_id = ",
    );
    builder.push_bind(&person_id);
    builder.push(
        " UNION \
             SELECT media_item_id FROM media_item_crew WHERE person_id = ",
    );
    builder.push_bind(&person_id);
    builder.push(" )");
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Delete a person by their id.
///
/// Cast and crew credits in `media_item_cast` and `media_item_crew` are
/// cascade-deleted automatically (ON DELETE CASCADE on the FK). This is
/// idempotent — deleting a nonexistent person returns `Ok(())`.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete(write_actor: &WriteActorHandle, id: PersonId) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::People,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    crate::models::provider_id::delete_for_entity(
        write_actor,
        crate::models::provider_id::ProviderIdEntity::Person,
        &crate::models::provider_id::person_ref(&id),
    )
    .await?;
    Ok(())
}
