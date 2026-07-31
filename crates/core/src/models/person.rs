//! Cast & crew data model — people, cast roles, and crew credits (MAR-020).
//!
//! People are stored in a flat `people` table. Two join tables —
//! `media_item_cast` (acting roles with character_name + billing_order) and
//! `media_item_crew` (production roles with job title) — link people to media
//! items. Both use the same `media_item_id`-level convention as genres
//! (MAR-019).

use crate::domain::{ItemId, PersonId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// People
// ---------------------------------------------------------------------------

/// A person — actor, director, writer, etc.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Person {
    pub id: PersonId,
    pub name: String,
    pub provider_id: Option<String>,
    pub headshot_url: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new person row.
#[derive(Debug, Clone)]
pub struct NewPerson {
    pub name: String,
    pub provider_id: Option<String>,
    pub headshot_url: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

// ---------------------------------------------------------------------------
// Media item cast (acting roles)
// ---------------------------------------------------------------------------

/// A join-row linking a media item to an actor via a cast role.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemCast {
    pub id: i64,
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub character_name: Option<String>,
    pub billing_order: Option<i64>,
    pub created_at: i64,
}

/// Fields needed to credit a person as cast on a media item.
#[derive(Debug, Clone)]
pub struct NewMediaItemCast {
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub character_name: Option<String>,
    pub billing_order: Option<i64>,
    pub created_at: i64,
}

// ---------------------------------------------------------------------------
// Media item crew (production roles)
// ---------------------------------------------------------------------------

/// A join-row linking a media item to a crew member.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemCrew {
    pub id: i64,
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub job: String,
    pub created_at: i64,
}

/// Fields needed to credit a person as crew on a media item.
#[derive(Debug, Clone)]
pub struct NewMediaItemCrew {
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub job: String,
    pub created_at: i64,
}

// ---------------------------------------------------------------------------
// Person repository functions
// ---------------------------------------------------------------------------

/// Insert a new person and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewPerson) -> Result<Person, ModelError> {
    sqlx::query_as::<_, Person>(
        "INSERT INTO people (name, provider_id, headshot_url, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         RETURNING id, name, provider_id, headshot_url, created_at, updated_at",
    )
    .bind(&new.name)
    .bind(&new.provider_id)
    .bind(&new.headshot_url)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a person by their id.
pub async fn find_by_id(pool: &SqlitePool, id: PersonId) -> Result<Person, ModelError> {
    sqlx::query_as::<_, Person>(
        "SELECT id, name, provider_id, headshot_url, created_at, updated_at \
         FROM people WHERE id = ?1",
    )
    .bind(id)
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
    pool: &SqlitePool,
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

    sqlx::query_as::<_, MediaItemCast>(
        "INSERT INTO media_item_cast \
         (media_item_id, person_id, character_name, billing_order, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         RETURNING id, media_item_id, person_id, character_name, billing_order, created_at",
    )
    .bind(new.media_item_id)
    .bind(new.person_id)
    .bind(&new.character_name)
    .bind(new.billing_order)
    .bind(new.created_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Parameters for removing a cast credit.
#[derive(Debug, Clone)]
pub struct UncreditCastParams<'a> {
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub character_name: Option<&'a str>,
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
    .bind(params.media_item_id)
    .bind(params.person_id)
    .bind(params.character_name)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(result.rows_affected() > 0)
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
    pool: &SqlitePool,
    new: &NewMediaItemCrew,
) -> Result<MediaItemCrew, ModelError> {
    sqlx::query_as::<_, MediaItemCrew>(
        "INSERT INTO media_item_crew (media_item_id, person_id, job, created_at) \
         VALUES (?1, ?2, ?3, ?4) \
         RETURNING id, media_item_id, person_id, job, created_at",
    )
    .bind(new.media_item_id)
    .bind(new.person_id)
    .bind(&new.job)
    .bind(new.created_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Parameters for removing a crew credit.
#[derive(Debug, Clone)]
pub struct UncreditCrewParams<'a> {
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub job: &'a str,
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
    .bind(params.media_item_id)
    .bind(params.person_id)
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

/// A cast row joined with the person's name for embedding in item responses.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CastWithPerson {
    pub id: i64,
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub name: String,
    pub headshot_url: Option<String>,
    pub character_name: Option<String>,
    pub billing_order: Option<i64>,
    pub created_at: i64,
}

/// A crew row joined with the person's name for embedding in item responses.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CrewWithPerson {
    pub id: i64,
    pub media_item_id: ItemId,
    pub person_id: PersonId,
    pub name: String,
    pub headshot_url: Option<String>,
    pub job: String,
    pub created_at: i64,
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
        map.entry(row.media_item_id).or_default().push(row);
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
        map.entry(row.media_item_id).or_default().push(row);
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
pub async fn count_items_by_person(
    pool: &SqlitePool,
    person_id: PersonId,
) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(DISTINCT media_item_id) as \"count!\" FROM ( \
         SELECT media_item_id FROM media_item_cast WHERE person_id = ?1 \
         UNION \
         SELECT media_item_id FROM media_item_crew WHERE person_id = ?1 \
         )",
    )
    .bind(person_id)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(row.0)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{LibraryId, PersonId};
    use crate::models::library::{insert as insert_lib, Library, LibraryType, NewLibrary};
    use crate::models::media_item::{self, NewMediaItem};
    use crate::test_support::{now_secs, test_pool};

    fn now() -> i64 {
        now_secs()
    }

    async fn insert_test_library(pool: &SqlitePool) -> Library {
        let t = now();
        insert_lib(
            pool,
            &NewLibrary {
                name: format!("test_lib_person_{}", t),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library")
    }

    async fn insert_test_item(
        pool: &SqlitePool,
        library_id: LibraryId,
        path: &str,
    ) -> media_item::MediaItem {
        let t = now();
        media_item::insert(
            pool,
            &NewMediaItem {
                library_id,
                path: path.to_owned(),
                size: 1024,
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
        .expect("insert item")
    }

    // -------------------------------------------------------------------
    // Person CRUD
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn insert_and_find_person() {
        let pool = test_pool().await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: Some("tmdb-6384".to_owned()),
                headshot_url: Some("https://example.com/keanu.jpg".to_owned()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert person");

        assert_eq!(person.name, "Keanu Reeves");
        assert_eq!(person.provider_id.as_deref(), Some("tmdb-6384"));
        assert!(person.id > PersonId(0));

        let found = find_by_id(&pool, person.id).await.expect("find by id");
        assert_eq!(found, person);
    }

    #[tokio::test]
    async fn find_by_id_returns_not_found_for_nonexistent_id() {
        let pool = test_pool().await;
        let result = find_by_id(&pool, PersonId(9999)).await;
        assert!(result.is_err());
        match result.unwrap_err() {
            ModelError::PersonNotFound(msg) => assert!(msg.contains("9999")),
            e => panic!("expected PersonNotFound, got {e:?}"),
        }
    }

    #[tokio::test]
    async fn find_all_returns_people_ordered_by_name() {
        let pool = test_pool().await;
        let t = now();

        insert(
            &pool,
            &NewPerson {
                name: "Zoe Saldana".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert zoe");

        insert(
            &pool,
            &NewPerson {
                name: "Al Pacino".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert al");

        let all = find_all(&pool).await.expect("find all");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].name, "Al Pacino");
        assert_eq!(all[1].name, "Zoe Saldana");
    }

    #[tokio::test]
    async fn find_by_name_returns_person_when_found() {
        let pool = test_pool().await;
        let t = now();

        insert(
            &pool,
            &NewPerson {
                name: "Scarlett Johansson".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        let found = find_by_name(&pool, "Scarlett Johansson")
            .await
            .expect("find by name");
        assert!(found.is_some());
        assert_eq!(found.unwrap().name, "Scarlett Johansson");
    }

    #[tokio::test]
    async fn find_by_name_returns_none_when_not_found() {
        let pool = test_pool().await;
        let found = find_by_name(&pool, "No Such Person")
            .await
            .expect("find by name");
        assert!(found.is_none());
    }

    #[tokio::test]
    async fn delete_person_succeeds() {
        let pool = test_pool().await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Temp Person".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        delete(&pool, person.id).await.expect("delete");
        let result = find_by_id(&pool, person.id).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn delete_nonexistent_person_is_noop() {
        let pool = test_pool().await;
        delete(&pool, PersonId(9999))
            .await
            .expect("delete nonexistent");
    }

    // -------------------------------------------------------------------
    // Cast credit operations
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn credit_person_as_cast_with_character() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert person");

        let cast = credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit as cast");

        assert_eq!(cast.media_item_id, item.id);
        assert_eq!(cast.person_id, person.id);
        assert_eq!(cast.character_name.as_deref(), Some("Neo"));
        assert_eq!(cast.billing_order, Some(1));

        let cast_list = find_cast_for_item(&pool, item.id).await.expect("find cast");
        assert_eq!(cast_list.len(), 1);
        assert_eq!(cast_list[0].name, "Keanu Reeves");
        assert_eq!(cast_list[0].character_name.as_deref(), Some("Neo"));
    }

    #[tokio::test]
    async fn credit_person_as_cast_without_character_name() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/unknown.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Extra Actor".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert person");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: None,
                billing_order: Some(5),
                created_at: t,
            },
        )
        .await
        .expect("credit as cast");

        let cast_list = find_cast_for_item(&pool, item.id).await.expect("find cast");
        assert_eq!(cast_list.len(), 1);
        assert_eq!(cast_list[0].character_name, None);
    }

    #[tokio::test]
    async fn cast_ordered_by_billing_order() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person1 = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert p1");

        let person2 = insert(
            &pool,
            &NewPerson {
                name: "Carrie-Anne Moss".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert p2");

        // Insert out of billing order.
        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person2.id,
                character_name: Some("Trinity".to_owned()),
                billing_order: Some(2),
                created_at: t,
            },
        )
        .await
        .expect("credit p2");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person1.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit p1");

        let cast_list = find_cast_for_item(&pool, item.id).await.expect("find cast");
        assert_eq!(cast_list.len(), 2);
        assert_eq!(cast_list[0].name, "Keanu Reeves"); // billing_order 1
        assert_eq!(cast_list[1].name, "Carrie-Anne Moss"); // billing_order 2
    }

    #[tokio::test]
    async fn same_actor_different_characters_on_same_item() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/nutty_professor.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Eddie Murphy".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Sherman Klump".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit as sherman");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Buddy Love".to_owned()),
                billing_order: Some(2),
                created_at: t,
            },
        )
        .await
        .expect("credit as buddy");

        let cast_list = find_cast_for_item(&pool, item.id).await.expect("find cast");
        assert_eq!(cast_list.len(), 2);
    }

    #[tokio::test]
    async fn duplicate_cast_credit_rejected() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("first credit");

        let result = credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn credit_as_cast_rejects_negative_billing_order() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        let result = credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(-1),
                created_at: t,
            },
        )
        .await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn null_billing_order_sorts_last() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person1 = insert(
            &pool,
            &NewPerson {
                name: "Extra Actor".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert extra");

        let person2 = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert keanu");

        // Extra with no billing order (NULL).
        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person1.id,
                character_name: Some("Background #3".to_owned()),
                billing_order: None,
                created_at: t,
            },
        )
        .await
        .expect("credit extra");

        // Keanu with billing_order 1.
        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person2.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit keanu");

        let cast = find_cast_for_item(&pool, item.id).await.expect("find cast");
        assert_eq!(cast.len(), 2);
        // Keanu (billing_order=1) should come first, NULL last.
        assert_eq!(cast[0].name, "Keanu Reeves");
        assert_eq!(cast[1].name, "Extra Actor");
        assert!(cast[1].billing_order.is_none());
    }

    #[tokio::test]
    async fn uncredit_cast_removes_existing_credit() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit");

        let removed = uncredit_cast(
            &pool,
            &UncreditCastParams {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Neo"),
            },
        )
        .await
        .expect("uncredit");

        assert!(removed);
        let cast = find_cast_for_item(&pool, item.id).await.expect("find cast");
        assert!(cast.is_empty());
    }

    #[tokio::test]
    async fn uncredit_cast_returns_false_for_nonexistent_credit() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;

        let removed = uncredit_cast(
            &pool,
            &UncreditCastParams {
                media_item_id: item.id,
                person_id: PersonId(9999),
                character_name: Some("Nobody"),
            },
        )
        .await
        .expect("uncredit");

        assert!(!removed);
    }

    #[tokio::test]
    async fn uncredit_cast_with_null_character_name() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/unknown.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Extra".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: None,
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit");

        let removed = uncredit_cast(
            &pool,
            &UncreditCastParams {
                media_item_id: item.id,
                person_id: person.id,
                character_name: None,
            },
        )
        .await
        .expect("uncredit");

        assert!(removed);
    }

    #[tokio::test]
    async fn uncredit_cast_with_null_only_removes_one_when_duplicates_exist() {
        // SQLite UNIQUE treats NULLs as distinct, so two credit_as_cast calls
        // with character_name=None for the same (media_item_id, person_id) both
        // succeed. uncredit_cast must only remove one row (LIMIT 1 guard).
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/unknown.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Extra".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        // Insert two NULL-character credits (both succeed due to SQLite NULL behavior).
        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: None,
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("first credit");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: None,
                billing_order: Some(2),
                created_at: t,
            },
        )
        .await
        .expect("second credit");

        let cast_before = find_cast_for_item(&pool, item.id).await.expect("find cast");
        assert_eq!(
            cast_before.len(),
            2,
            "both NULL-character credits should exist"
        );

        // Uncredit — should only remove one.
        let removed = uncredit_cast(
            &pool,
            &UncreditCastParams {
                media_item_id: item.id,
                person_id: person.id,
                character_name: None,
            },
        )
        .await
        .expect("uncredit");

        assert!(removed);
        let cast_after = find_cast_for_item(&pool, item.id).await.expect("find cast");
        assert_eq!(
            cast_after.len(),
            1,
            "only one NULL-character credit should remain"
        );
    }

    // -------------------------------------------------------------------
    // Crew credit operations
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn credit_person_as_crew_with_job() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Christopher Nolan".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert person");

        let crew = credit_as_crew(
            &pool,
            &NewMediaItemCrew {
                media_item_id: item.id,
                person_id: person.id,
                job: "Director".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("credit as crew");

        assert_eq!(crew.job, "Director");

        let crew_list = find_crew_for_item(&pool, item.id).await.expect("find crew");
        assert_eq!(crew_list.len(), 1);
        assert_eq!(crew_list[0].name, "Christopher Nolan");
        assert_eq!(crew_list[0].job, "Director");
    }

    #[tokio::test]
    async fn same_person_multiple_crew_roles_on_same_item() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Christopher Nolan".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        credit_as_crew(
            &pool,
            &NewMediaItemCrew {
                media_item_id: item.id,
                person_id: person.id,
                job: "Director".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("director");

        credit_as_crew(
            &pool,
            &NewMediaItemCrew {
                media_item_id: item.id,
                person_id: person.id,
                job: "Writer".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("writer");

        let crew_list = find_crew_for_item(&pool, item.id).await.expect("find crew");
        assert_eq!(crew_list.len(), 2);
        let jobs: Vec<&str> = crew_list.iter().map(|c| c.job.as_str()).collect();
        assert!(jobs.contains(&"Director"));
        assert!(jobs.contains(&"Writer"));
    }

    #[tokio::test]
    async fn duplicate_crew_credit_rejected() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Christopher Nolan".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        credit_as_crew(
            &pool,
            &NewMediaItemCrew {
                media_item_id: item.id,
                person_id: person.id,
                job: "Director".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("first credit");

        let result = credit_as_crew(
            &pool,
            &NewMediaItemCrew {
                media_item_id: item.id,
                person_id: person.id,
                job: "Director".to_owned(),
                created_at: t,
            },
        )
        .await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn uncredit_crew_removes_existing_credit() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Christopher Nolan".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        credit_as_crew(
            &pool,
            &NewMediaItemCrew {
                media_item_id: item.id,
                person_id: person.id,
                job: "Director".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("credit");

        let removed = uncredit_crew(
            &pool,
            &UncreditCrewParams {
                media_item_id: item.id,
                person_id: person.id,
                job: "Director",
            },
        )
        .await
        .expect("uncredit");

        assert!(removed);
        let crew = find_crew_for_item(&pool, item.id).await.expect("find crew");
        assert!(crew.is_empty());
    }

    #[tokio::test]
    async fn uncredit_crew_returns_false_for_nonexistent_credit() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;

        let removed = uncredit_crew(
            &pool,
            &UncreditCrewParams {
                media_item_id: item.id,
                person_id: PersonId(9999),
                job: "Gaffer",
            },
        )
        .await
        .expect("uncredit");

        assert!(!removed);
    }

    // -------------------------------------------------------------------
    // Cascade / batch operations
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn deleting_media_item_removes_cast_credits_but_not_person() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert person");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit");

        // Delete the media item.
        media_item::delete(&pool, item.id)
            .await
            .expect("delete item");

        // Cast credits should be gone.
        let cast = find_cast_for_item(&pool, item.id).await.expect("find cast");
        assert!(cast.is_empty());

        // Person should still exist.
        let found = find_by_id(&pool, person.id).await.expect("find person");
        assert_eq!(found.name, "Keanu Reeves");
    }

    #[tokio::test]
    async fn deleting_person_cascades_cast_and_crew_credits() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert person");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("cast");

        credit_as_crew(
            &pool,
            &NewMediaItemCrew {
                media_item_id: item.id,
                person_id: person.id,
                job: "Stunt Coordinator".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("crew");

        delete(&pool, person.id).await.expect("delete person");

        // Item should still exist.
        let found_item = media_item::find_by_id(&pool, item.id).await;
        assert!(found_item.is_ok());

        // Cast should be gone.
        let cast = find_cast_for_item(&pool, item.id).await.expect("find cast");
        assert!(cast.is_empty());
    }

    #[tokio::test]
    async fn batch_fetch_cast_for_multiple_items() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item1 = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let item2 = insert_test_item(&pool, lib.id, "/movies/john_wick.mkv").await;
        let t = now();

        let keanu = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert keanu");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item1.id,
                person_id: keanu.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit matrix");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item2.id,
                person_id: keanu.id,
                character_name: Some("John Wick".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit wick");

        let map = find_cast_for_items_batch(&pool, &[item1.id, item2.id])
            .await
            .expect("batch fetch");

        assert_eq!(map.len(), 2);
        assert_eq!(map[&item1.id][0].character_name.as_deref(), Some("Neo"));
        assert_eq!(
            map[&item2.id][0].character_name.as_deref(),
            Some("John Wick")
        );
    }

    #[tokio::test]
    async fn count_credits_by_person_counts_both_cast_and_crew() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("cast");

        credit_as_crew(
            &pool,
            &NewMediaItemCrew {
                media_item_id: item.id,
                person_id: person.id,
                job: "Producer".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("crew");

        let count = count_credits_by_person(&pool, person.id)
            .await
            .expect("count");
        assert_eq!(count, 2);
    }

    #[tokio::test]
    async fn count_credits_by_person_zero_when_no_credits() {
        let pool = test_pool().await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Unknown Person".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        let count = count_credits_by_person(&pool, person.id)
            .await
            .expect("count");
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn count_credits_by_people_batch_works() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let keanu = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert keanu");

        let moss = insert(
            &pool,
            &NewPerson {
                name: "Carrie-Anne Moss".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert moss");

        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: keanu.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit");

        let counts = count_credits_by_people_batch(&pool, &[keanu.id, moss.id])
            .await
            .expect("batch count");

        assert_eq!(counts.get(&keanu.id).copied().unwrap_or(0), 1);
        assert_eq!(counts.get(&moss.id).copied().unwrap_or(0), 0);
    }

    #[tokio::test]
    async fn count_items_by_person_deduplicates_cast_and_crew() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
        let t = now();

        let person = insert(
            &pool,
            &NewPerson {
                name: "Keanu Reeves".to_owned(),
                provider_id: None,
                headshot_url: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");

        // Same person is both cast and crew on the same item.
        credit_as_cast(
            &pool,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("cast");

        credit_as_crew(
            &pool,
            &NewMediaItemCrew {
                media_item_id: item.id,
                person_id: person.id,
                job: "Producer".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("crew");

        // Should count as 1 distinct item, not 2.
        let count = count_items_by_person(&pool, person.id)
            .await
            .expect("count");
        assert_eq!(count, 1);
    }
}
