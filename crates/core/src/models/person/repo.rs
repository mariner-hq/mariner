use super::model::{
    CastWithPerson, CrewWithPerson, MediaItemCast, MediaItemCrew, NewMediaItemCast,
    NewMediaItemCrew, NewPerson, Person, UncreditCastParams, UncreditCrewParams,
};
use crate::domain::{ItemId, MediaItemCastId, MediaItemCrewId, PersonId};
use crate::models::error::ModelError;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::parental::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

// ---------------------------------------------------------------------------
// Person repository functions
// ---------------------------------------------------------------------------

/// Insert a new person and return the full row with its generated id.
pub async fn insert(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    new: &NewPerson,
) -> Result<Person, ModelError> {
    let id = PersonId::new();
    sqlx::query_as::<_, Person>(
        "INSERT INTO people (id, name, provider_id, headshot_url, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             RETURNING id, name, provider_id, headshot_url, created_at, updated_at",
    )
    .bind(id)
    .bind(&new.name)
    .bind(&new.provider_id)
    .bind(&new.headshot_url)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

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

/// Find a person by name (case-sensitive exact match).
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

/// Find a person by name (case-insensitive), returning `None` if no match.
/// Used by the enrichment pipeline to avoid duplicates from providers with
/// inconsistent casing.
pub async fn find_by_name_case_insensitive(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    name: &str,
) -> Result<Option<Person>, ModelError> {
    sqlx::query_as::<_, Person>(
        "SELECT id, name, provider_id, headshot_url, created_at, updated_at \
             FROM people WHERE LOWER(name) = LOWER(?1)",
    )
    .bind(name)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find persons by exact names (case-sensitive, used after normalize_name).
/// Returns only the persons that exist — missing names are silently omitted.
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

/// Insert multiple persons in a single query. Returns all inserted rows with
/// their generated IDs. Caller must ensure no name conflicts (SQLite has no
/// UNIQUE on people.name, but duplicate names are undesirable).
pub async fn insert_batch(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    persons: &[NewPerson],
) -> Result<Vec<Person>, ModelError> {
    if persons.is_empty() {
        return Ok(vec![]);
    }
    use sqlx::QueryBuilder;
    let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
        "INSERT INTO people (id, name, provider_id, headshot_url, created_at, updated_at) ",
    );
    qb.push_values(persons.iter(), |mut b, p| {
        b.push_bind(PersonId::new());
        b.push_bind(&p.name);
        b.push_bind(&p.provider_id);
        b.push_bind(&p.headshot_url);
        b.push_bind(p.created_at);
        b.push_bind(p.updated_at);
    });
    qb.push(" RETURNING id, name, provider_id, headshot_url, created_at, updated_at");
    qb.build_query_as::<Person>()
        .fetch_all(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Credit multiple persons as cast in a single query.
/// Validation (non-negative billing_order) is assumed done by caller.
pub async fn credit_as_cast_batch(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    credits: &[NewMediaItemCast],
) -> Result<(), ModelError> {
    if credits.is_empty() {
        return Ok(());
    }
    use sqlx::QueryBuilder;
    let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
        "INSERT INTO media_item_cast \
             (id, media_item_id, person_id, character_name, billing_order, created_at) ",
    );
    qb.push_values(credits.iter(), |mut b, c| {
        b.push_bind(MediaItemCastId::new());
        b.push_bind(&c.media_item_id);
        b.push_bind(&c.person_id);
        b.push_bind(&c.character_name);
        b.push_bind(c.billing_order);
        b.push_bind(c.created_at);
    });
    qb.build()
        .execute(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Credit multiple persons as crew in a single query.
pub async fn credit_as_crew_batch(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    credits: &[NewMediaItemCrew],
) -> Result<(), ModelError> {
    if credits.is_empty() {
        return Ok(());
    }
    use sqlx::QueryBuilder;
    let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
        "INSERT INTO media_item_crew (id, media_item_id, person_id, job, created_at) ",
    );
    qb.push_values(credits.iter(), |mut b, c| {
        b.push_bind(MediaItemCrewId::new());
        b.push_bind(&c.media_item_id);
        b.push_bind(&c.person_id);
        b.push_bind(&c.job);
        b.push_bind(c.created_at);
    });
    qb.build()
        .execute(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete a person by their id.
///
/// Cast and crew credits in `media_item_cast` and `media_item_crew` are
/// cascade-deleted automatically (ON DELETE CASCADE on the FK). This is
/// idempotent — deleting a nonexistent person returns `Ok(())`.
pub async fn delete(pool: &SqlitePool, id: PersonId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM people WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

// ---------------------------------------------------------------------------
// Cast join operations (media_item_cast)
// ---------------------------------------------------------------------------

/// Credit a person as cast on a media item. Inserts into `media_item_cast`.
///
/// NOTE: SQLite treats NULLs as distinct in UNIQUE constraints, so two
/// calls with `character_name = None` for the same `(media_item_id,
/// person_id)` will both succeed. Callers should guard against duplicate
/// NULL-character cast credits at the application layer.
///
/// # Errors
///
/// Returns `DatabaseError` if the same `(media_item_id, person_id,
/// character_name)` triple already exists (violates the UNIQUE constraint).
pub async fn credit_as_cast(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    new: &NewMediaItemCast,
) -> Result<MediaItemCast, ModelError> {
    // Reject negative billing_order — nonsensical for display ordering.
    if let Some(order) = new.billing_order {
        if order < 0 {
            return Err(ModelError::DatabaseError(
                "billing_order must be non-negative".to_string(),
            ));
        }
    }

    let id = MediaItemCastId::new();
    sqlx::query_as::<_, MediaItemCast>(
        "INSERT INTO media_item_cast \
             (id, media_item_id, person_id, character_name, billing_order, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             RETURNING id, media_item_id, person_id, character_name, billing_order, created_at",
    )
    .bind(id)
    .bind(&new.media_item_id)
    .bind(&new.person_id)
    .bind(&new.character_name)
    .bind(new.billing_order)
    .bind(new.created_at)
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Remove a cast credit from a media item.
///
/// When `character_name` is `None`, only one row is removed even if duplicate
/// NULL-character credits exist (SQLite treats NULLs as distinct in UNIQUE
/// constraints, so calling `credit_as_cast` twice with `character_name = None`
/// creates two rows; this function removes exactly one).
pub async fn uncredit_cast(
    pool: &SqlitePool,
    params: &UncreditCastParams<'_>,
) -> Result<bool, ModelError> {
    // Use a subquery to pick one matching row id; direct DELETE … LIMIT 1
    // requires SQLITE_ENABLE_UPDATE_DELETE_LIMIT which is not guaranteed.
    let result = sqlx::query(
        "DELETE FROM media_item_cast WHERE id = ( \
             SELECT id FROM media_item_cast \
             WHERE media_item_id = ?1 AND person_id = ?2 \
               AND character_name IS NOT DISTINCT FROM ?3 \
             LIMIT 1 \
             )",
    )
    .bind(&params.media_item_id)
    .bind(&params.person_id)
    .bind(params.character_name)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(result.rows_affected() > 0)
}

/// Clear all cast credits for a media item — used before re-enrichment
/// to replace stale entries with fresh provider data (MAR-024).
pub async fn clear_cast_for_item(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    media_item_id: ItemId,
) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM media_item_cast WHERE media_item_id = ?1")
        .bind(media_item_id)
        .execute(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Clear all crew credits for a media item — used before re-enrichment
/// to replace stale entries with fresh provider data (MAR-024).
pub async fn clear_crew_for_item(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    media_item_id: ItemId,
) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM media_item_crew WHERE media_item_id = ?1")
        .bind(media_item_id)
        .execute(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Find all cast roles for a single media item, ordered by billing_order.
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

// ---------------------------------------------------------------------------
// Crew join operations (media_item_crew)
// ---------------------------------------------------------------------------

/// Credit a person as crew on a media item. Inserts into `media_item_crew`.
///
/// # Errors
///
/// Returns `DatabaseError` if the same `(media_item_id, person_id, job)`
/// triple already exists (violates the UNIQUE constraint).
pub async fn credit_as_crew(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    new: &NewMediaItemCrew,
) -> Result<MediaItemCrew, ModelError> {
    let id = MediaItemCrewId::new();
    sqlx::query_as::<_, MediaItemCrew>(
        "INSERT INTO media_item_crew (id, media_item_id, person_id, job, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             RETURNING id, media_item_id, person_id, job, created_at",
    )
    .bind(id)
    .bind(&new.media_item_id)
    .bind(&new.person_id)
    .bind(&new.job)
    .bind(new.created_at)
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Remove a crew credit from a media item.
pub async fn uncredit_crew(
    pool: &SqlitePool,
    params: &UncreditCrewParams<'_>,
) -> Result<bool, ModelError> {
    let result = sqlx::query(
        "DELETE FROM media_item_crew \
             WHERE media_item_id = ?1 AND person_id = ?2 AND job = ?3",
    )
    .bind(&params.media_item_id)
    .bind(&params.person_id)
    .bind(params.job)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(result.rows_affected() > 0)
}

/// Find all crew roles for a single media item, ordered by job.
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

// ---------------------------------------------------------------------------
// Batch-fetch helpers (per-item queries for embedding in item responses)
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Credit counting (for person list/detail endpoints)
// ---------------------------------------------------------------------------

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
/// `restriction` (MAR-034) optionally excludes items whose content rating
/// exceeds the user's maximum, mirroring the person credits listing.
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
