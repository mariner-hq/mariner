//! Indexed candidate retrieval for movie affinity. Only summary signals cross
//! the repository boundary; the service ranks before hydrating cards.

use super::repo::push_visibility_item;
use crate::models::error::ModelError;
use crate::{GenreId, ItemId, LibraryId, PersonId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

#[derive(Debug, sqlx::FromRow)]
pub struct MovieSignals {
    pub id: ItemId,
    pub provider: Option<String>,
    pub provider_id: Option<String>,
    pub franchise_id: Option<String>,
    pub year: Option<i64>,
    pub original_language: Option<String>,
    pub original_country: Option<String>,
    #[sqlx(json)]
    pub genres: Vec<GenreId>,
    #[sqlx(json)]
    pub leads: Vec<(PersonId, i64)>,
    #[sqlx(json)]
    pub identities: Vec<(String, String)>,
}

// Inlined at each indexed membership lookup: grants and rating parameters
// bind once, without building a catalog-wide list of visible ids.
fn push_visible(
    b: &mut QueryBuilder<Sqlite>,
    allowed: Option<&[LibraryId]>,
    restriction: Option<&ContentRestriction>,
) {
    b.push(
        "WITH visible(id) AS NOT MATERIALIZED (
        SELECT mi.id FROM media_items mi
        CROSS JOIN libraries l ON l.id = mi.library_id
        LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id
        WHERE l.type = 'movie' AND mi.missing_since IS NULL
          AND mi.season_id IS NULL AND mi.album_id IS NULL",
    );
    push_visibility_item(b, allowed, restriction);
}

// Each correlated subquery is a covering range lookup or an entity-key
// lookup. Unknown billing is not evidence of a leading role.
const SIGNALS: &str = "
 SELECT c.id, mm.provider, mm.provider_id, mm.franchise_id,
        COALESCE(CAST(oy.override_value AS INTEGER), mm.year) AS year,
        mm.original_language, mm.original_country,
        (SELECT json_group_array(genre_id) FROM (
            SELECT genre_id FROM media_item_genres WHERE media_item_id = c.id
            ORDER BY genre_id LIMIT 16
        )) AS genres,
        (SELECT json_group_array(json_array(person_id, billing_order)) FROM (
            SELECT person_id, billing_order FROM media_item_cast
            WHERE media_item_id = c.id AND billing_order BETWEEN 0 AND 4
            ORDER BY billing_order, person_id LIMIT 5
        )) AS leads,
        (SELECT json_group_array(json_array(provider, provider_key))
         FROM provider_ids WHERE entity_type = 'movie' AND entity_id = c.id) AS identities
 FROM candidates c
 LEFT JOIN media_metadata mm ON mm.media_item_id = c.id
 LEFT JOIN metadata_overrides oy ON oy.media_item_id = c.id AND oy.field_name = 'year'";

// Independent quotas prevent a common genre from displacing the franchise
// or the leads. Only visible, non-source movies spend a lane's quota.
fn push_candidates(
    b: &mut QueryBuilder<Sqlite>,
    seed: &MovieSignals,
    allowed: Option<&[LibraryId]>,
    restriction: Option<&ContentRestriction>,
) {
    push_visible(b, allowed, restriction);
    b.push(" AND mi.id <> ")
        .push_bind(seed.id.clone())
        .push("), hits(id) AS (SELECT NULL WHERE 0");
    if let (Some(provider), Some(franchise)) = (&seed.provider, &seed.franchise_id) {
        b.push(
            " UNION ALL SELECT * FROM (SELECT m.media_item_id FROM media_metadata m
              CROSS JOIN visible v ON v.id = m.media_item_id WHERE m.provider = ",
        )
        .push_bind(provider.to_owned())
        .push(" AND m.franchise_id = ")
        .push_bind(franchise.to_owned())
        .push(" ORDER BY m.year, m.media_item_id LIMIT 64)");
    }
    for (person, _) in &seed.leads {
        b.push(
            " UNION ALL SELECT * FROM (SELECT a.media_item_id FROM media_item_cast a
              CROSS JOIN visible v ON v.id = a.media_item_id WHERE a.person_id = ",
        )
        .push_bind(person.clone())
        .push(" AND a.billing_order BETWEEN 0 AND 4 ORDER BY a.billing_order, a.media_item_id LIMIT 64)");
    }
    for genre in seed.genres.iter().take(8) {
        b.push(
            " UNION ALL SELECT * FROM (SELECT g.media_item_id FROM media_item_genres g
              CROSS JOIN visible v ON v.id = g.media_item_id WHERE g.genre_id = ",
        )
        .push_bind(genre.clone())
        .push(" ORDER BY g.media_item_id DESC LIMIT 96)");
    }
    // Deduplicate once after the limits rather than sorting each lane for a merge union.
    b.push("), candidates AS MATERIALIZED (SELECT DISTINCT id FROM hits)")
        .push(SIGNALS);
}

pub async fn related_movies(
    pool: &SqlitePool,
    id: &ItemId,
    allowed: Option<&[LibraryId]>,
    restriction: Option<&ContentRestriction>,
) -> Result<(MovieSignals, Vec<MovieSignals>), ModelError> {
    // Both lookups must see the same identity across a concurrent rematch.
    let mut tx = pool.begin().await?;
    let mut b = QueryBuilder::new("");
    push_visible(&mut b, allowed, restriction);
    b.push(" AND mi.id = ")
        .push_bind(id.clone())
        .push("), candidates AS (SELECT id FROM visible)")
        .push(SIGNALS);
    let seed = b
        .build_query_as::<MovieSignals>()
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))?;
    let mut b = QueryBuilder::new("");
    push_candidates(&mut b, &seed, allowed, restriction);
    let rows = b.build_query_as().fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok((seed, rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_pool;
    use sqlx::Row;

    #[tokio::test]
    async fn related_movies_bound_common_genres_and_seek_membership_indexes() {
        let pool = test_pool().await;
        // Bulk synthetic input keeps the scale test independent of scanner
        // and writer throughput. The franchise is outside the genre window.
        sqlx::raw_sql(include_str!(
            "../../test_support/fixtures/movie_affinity.sql"
        ))
        .execute(&pool)
        .await
        .unwrap();
        let id = ItemId::parse_str("00000000-0000-4000-8000-000000000001").unwrap();
        let start = std::time::Instant::now();
        let (source, rows) = related_movies(&pool, &id, None, None).await.unwrap();
        eprintln!(
            "10k common-genre candidate retrieval: {:?}",
            start.elapsed()
        );
        assert_eq!(rows.len(), 98);
        assert!(rows.iter().any(|r| r.id.as_str().ends_with("000002")));
        assert!(rows.iter().any(|r| r.id.as_str().ends_with("000003")));

        assert_indexed(&pool, &source, None, None).await;

        // A seed at the head of the genre index must not consume a slot.
        let newest = ItemId::parse_str("00000000-0000-4000-8000-000000010000").unwrap();
        let (_, neighbors) = related_movies(&pool, &newest, None, None).await.unwrap();
        assert_eq!(neighbors.len(), 96);
        assert!(neighbors.iter().all(|row| row.id != newest));

        sqlx::raw_sql(include_str!(
            "../../test_support/fixtures/movie_affinity_restricted.sql"
        ))
        .execute(&pool)
        .await
        .unwrap();
        let allowed = [LibraryId::parse_str("00000000-0000-4000-8000-000000000000").unwrap()];
        let ceiling = ContentRestriction::from_max_rating("PG");
        let start = std::time::Instant::now();
        let (source, rows) = related_movies(&pool, &id, Some(&allowed), Some(&ceiling))
            .await
            .unwrap();
        eprintln!("10k restricted candidate retrieval: {:?}", start.elapsed());
        let mut ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
        ids.sort_unstable();
        assert_eq!(
            ids,
            [
                "00000000-0000-4000-8000-000000000002",
                "00000000-0000-4000-8000-000000000003",
                "00000000-0000-4000-8000-000000000004",
            ]
        );
        assert_indexed(&pool, &source, Some(&allowed), Some(&ceiling)).await;
    }

    async fn assert_indexed(
        pool: &SqlitePool,
        source: &MovieSignals,
        allowed: Option<&[LibraryId]>,
        restriction: Option<&ContentRestriction>,
    ) {
        let mut b = QueryBuilder::new("EXPLAIN QUERY PLAN ");
        push_candidates(&mut b, source, allowed, restriction);
        let details = b
            .build()
            .fetch_all(pool)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.get::<String, _>("detail"))
            .collect::<Vec<_>>()
            .join("\n");
        eprintln!("{details}");
        assert!(!details.contains("MATERIALIZE visible"), "{details}");
        assert!(!details.contains("SCAN mi"), "{details}");
        for index in [
            "idx_movie_franchise",
            "idx_genre_affinity",
            "idx_person_affinity",
            "idx_movie_billing",
        ] {
            assert!(details.contains(index), "{details}");
        }
        assert!(
            !details.contains("USE TEMP B-TREE FOR ORDER BY"),
            "{details}"
        );
    }
}
