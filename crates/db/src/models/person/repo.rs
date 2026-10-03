use super::model::{
    AggregatedCast, AggregatedCrew, CastWithPerson, CrewWithPerson, Person, PersonSort,
};
use crate::models::error::ModelError;
use crate::models::media_item::push_library_filter;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_filter_on};
#[cfg(any(test, feature = "test-utils"))]
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{ItemId, LibraryId, PersonId, SeasonId, ShowId};
use mariner_types::ContentRestriction;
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
#[cfg(any(test, feature = "test-utils"))]
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Person>, ModelError> {
    sqlx::query_as::<_, Person>(
        "SELECT id, name, provider_id, headshot_url, created_at, updated_at \
             FROM people ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// A person row paired with their visible credit count (distinct titles), the
/// row shape returned by [`search_by_name_like`] and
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

/// Find people whose name contains the query, each paired with their visible
/// credit count (distinct titles), ordered by credits DESC then name ASC,
/// capped — the search page's people section. SQLite LIKE is case-insensitive
/// for ASCII.
///
/// `restriction` and `allowed` scope both the count and the people returned:
/// a person with no credit the viewer may see is omitted. Credits come from
/// the shared CTE ([`push_visible_credits_cte`]), so this surface, the people
/// list, and the person detail all report the same number as the credits
/// listing.
pub async fn search_by_name_like(
    pool: &SqlitePool,
    query: &str,
    cap: i64,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<Vec<(Person, i64)>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("");
    push_visible_credits_cte(&mut builder, restriction, allowed);
    builder.push(
        "SELECT p.id, p.name, p.provider_id, p.headshot_url, p.created_at, p.updated_at, \
                cc.credit_count \
         FROM people p JOIN credit_counts cc ON cc.person_id = p.id \
         WHERE p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(" || '%' ORDER BY cc.credit_count DESC, p.name ASC LIMIT ");
    builder.push_bind(cap);

    let rows: Vec<PersonWithCredits> = builder
        .build_query_as()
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

/// List people in the requested order, each with their count of distinct
/// visible titles (non-episode items + TV shows, episodes rolled up into their
/// show). People with no visible credit are excluded, so the list never
/// surfaces a name whose content the viewer cannot open.
///
/// `roles` narrows the people to those holding at least one matching **visible**
/// credit — the literal `actor` matches any cast credit, anything else matches a
/// crew job case-insensitively (an empty slice is no role filter).
pub async fn find_paginated_by_credit_count(
    pool: &SqlitePool,
    offset: i64,
    limit: i64,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
    sort: PersonSort,
    roles: &[String],
) -> Result<Vec<(Person, i64)>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("");
    push_visible_credits_cte(&mut builder, restriction, allowed);
    builder.push(
        "SELECT p.id, p.name, p.provider_id, p.headshot_url, p.created_at, p.updated_at, \
                cc.credit_count \
         FROM people p JOIN credit_counts cc ON cc.person_id = p.id \
         WHERE 1 = 1 ",
    );
    push_role_filter(&mut builder, roles);
    builder.push(" ");
    builder.push(order_by(sort));
    builder.push(" LIMIT ");
    builder.push_bind(limit);
    builder.push(" OFFSET ");
    builder.push_bind(offset);

    let rows: Vec<PersonWithCredits> = builder
        .build_query_as()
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

/// Count people with at least one credit the viewer may see — the people
/// list's pagination total. Mirrors [`find_paginated_by_credit_count`].
pub async fn count_people_with_credits(
    pool: &SqlitePool,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
    roles: &[String],
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("");
    push_visible_credits_cte(&mut builder, restriction, allowed);
    builder.push("SELECT COUNT(*) FROM credit_counts cc JOIN people p ON p.id = cc.person_id");
    builder.push(" WHERE 1 = 1 ");
    push_role_filter(&mut builder, roles);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Narrow the people rows to those holding at least one matching credit **the
/// viewer may see**.
///
/// `actor` matches any cast credit; every other value matches a crew job
/// case-insensitively. An empty slice is no filter. The predicate reads
/// `visible_credits`, not the raw cast/crew tables, so a role held only on an
/// ungranted or above-ceiling title never matches — the filter cannot reveal
/// a credit the viewer is not allowed to open.
fn push_role_filter(b: &mut QueryBuilder<Sqlite>, roles: &[String]) {
    let wants_actor = roles.iter().any(|role| role.eq_ignore_ascii_case("actor"));
    let jobs: Vec<&str> = roles
        .iter()
        .filter(|role| !role.eq_ignore_ascii_case("actor"))
        .map(String::as_str)
        .collect();
    if !wants_actor && jobs.is_empty() {
        return;
    }

    b.push(" AND EXISTS (SELECT 1 FROM visible_credits vc WHERE vc.person_id = p.id AND (");
    let mut needs_or = false;
    if wants_actor {
        b.push(
            "EXISTS (SELECT 1 FROM media_item_cast mc \
                     WHERE mc.person_id = vc.person_id AND mc.media_item_id = vc.media_item_id)",
        );
        needs_or = true;
    }
    if !jobs.is_empty() {
        if needs_or {
            b.push(" OR ");
        }
        b.push(
            "EXISTS (SELECT 1 FROM media_item_crew mcr \
                     WHERE mcr.person_id = vc.person_id AND mcr.media_item_id = vc.media_item_id \
                       AND LOWER(mcr.job) IN (",
        );
        let mut separated = b.separated(", ");
        for job in jobs {
            separated.push_bind(job.to_lowercase());
        }
        b.push("))");
    }
    b.push("))");
}

/// Count a person's distinct visible titles (non-episode items + TV shows,
/// episodes rolled up into their show).
///
/// `0` when the person holds no credit the viewer may see. Equals the
/// person-credits listing's `total` by construction — both read the same
/// visible-credit predicate.
pub async fn count_unique_credits(
    pool: &SqlitePool,
    person_id: PersonId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("");
    push_visible_credits_cte(&mut builder, restriction, allowed);
    builder.push("SELECT credit_count FROM credit_counts WHERE person_id = ");
    builder.push_bind(person_id);

    let row: Option<(i64,)> = builder
        .build_query_as()
        .fetch_optional(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.map(|(count,)| count).unwrap_or(0))
}

/// The ORDER BY clause for a people listing. Credit counts read the shared
/// `credit_counts` CTE; recency reads `credit_recency` through a correlated
/// subquery — a join would put the role predicate's `AND` inside a `LEFT JOIN
/// ... ON`, where it stops filtering. Recency is the newest *visible* credit,
/// so an invisible credit can never reorder the list; SQLite orders NULLs last
/// under DESC, so never-credited people sink.
fn order_by(sort: PersonSort) -> &'static str {
    match sort {
        PersonSort::CreditsDesc => "ORDER BY cc.credit_count DESC, p.name ASC",
        PersonSort::CreditsAsc => "ORDER BY cc.credit_count ASC, p.name ASC",
        PersonSort::NameAsc => "ORDER BY p.name ASC",
        PersonSort::NameDesc => "ORDER BY p.name DESC",
        PersonSort::RecentlyCreditedDesc => {
            "ORDER BY (SELECT cr.last_credited_at FROM credit_recency cr \
                       WHERE cr.person_id = p.id) DESC, p.name ASC"
        }
    }
}

/// Push the `WITH credits … credit_recency` prefix that scopes every credit a
/// person holds to the titles the viewer may open.
///
/// `visible_credits` is the **only** place the grant (`allowed`) and parental
/// (`restriction`) filters are applied, and everything downstream reads it:
///
/// - `credit_counts(person_id, credit_count)` — distinct visible titles, so a
///   person who is actor, director, and writer on one title counts once and
///   episodes collapse into their show;
/// - `credit_recency(person_id, last_credited_at)` — the newest visible credit
///   row, so ordering by "recently credited" cannot be influenced by a credit
///   the viewer cannot see.
///
/// `title_id` is the show for an episode credit and the item otherwise (orphan
/// episodes whose show row is gone are excluded, as before). Ratings are read
/// from the show for episodes and from the item's metadata otherwise, mirroring
/// the person-credits listing.
fn push_visible_credits_cte(
    builder: &mut QueryBuilder<Sqlite>,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) {
    builder.push(
        "WITH credits AS ( \
             SELECT person_id, media_item_id, created_at FROM media_item_cast \
             UNION ALL \
             SELECT person_id, media_item_id, created_at FROM media_item_crew \
         ), visible_credits AS ( \
             SELECT c.person_id, c.media_item_id, c.created_at, \
                    COALESCE(ts.show_id, mi.id) AS title_id \
             FROM credits c \
             JOIN media_items mi ON mi.id = c.media_item_id \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             LEFT JOIN tv_seasons ts ON ts.id = mi.season_id \
             LEFT JOIN tv_shows show ON show.id = ts.show_id \
             WHERE (mi.season_id IS NULL",
    );
    push_library_filter(builder, allowed, "mi");
    push_content_rating_filter(builder, restriction);
    builder.push(") OR (mi.season_id IS NOT NULL AND ts.show_id IS NOT NULL");
    push_library_filter(builder, allowed, "show");
    push_content_rating_filter_on(builder, restriction, "show.content_rating");
    builder.push(
        ")), credit_counts AS ( \
             SELECT person_id, COUNT(DISTINCT title_id) AS credit_count \
             FROM visible_credits GROUP BY person_id \
         ), credit_recency AS ( \
             SELECT person_id, MAX(created_at) AS last_credited_at \
             FROM visible_credits GROUP BY person_id \
         ) ",
    );
}

/// Find a person by name (case-sensitive exact match).
#[cfg(any(test, feature = "test-utils"))]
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
#[cfg(any(test, feature = "test-utils"))]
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
#[cfg(any(test, feature = "test-utils"))]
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
#[cfg(any(test, feature = "test-utils"))]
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

/// Delete a person by their id.
///
/// Cast and crew credits in `media_item_cast` and `media_item_crew` are
/// cascade-deleted automatically (ON DELETE CASCADE on the FK). This is
/// idempotent — deleting a nonexistent person returns `Ok(())`.
#[cfg(any(test, feature = "test-utils"))]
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
