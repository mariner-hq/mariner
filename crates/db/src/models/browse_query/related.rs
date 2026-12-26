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

// Each correlated subquery is a covering range lookup or an entity-key
// lookup. Unknown billing is not evidence of a leading role.
const SIGNALS: &str = "
 SELECT mi.id, mm.provider, mm.provider_id, mm.franchise_id,
        COALESCE(CAST(oy.override_value AS INTEGER), mm.year) AS year,
        mm.original_language, mm.original_country,
        (SELECT json_group_array(genre_id) FROM (
            SELECT genre_id FROM media_item_genres WHERE media_item_id = mi.id
            ORDER BY genre_id LIMIT 16
        )) AS genres,
        (SELECT json_group_array(json_array(person_id, billing_order)) FROM (
            SELECT person_id, billing_order FROM media_item_cast
            WHERE media_item_id = mi.id AND billing_order BETWEEN 0 AND 4
            ORDER BY billing_order, person_id LIMIT 5
        )) AS leads,
        (SELECT json_group_array(json_array(provider, provider_key))
         FROM provider_ids WHERE entity_type = 'movie' AND entity_id = mi.id) AS identities
 FROM candidates c CROSS JOIN media_items mi ON mi.id = c.id
 CROSS JOIN libraries l ON l.id = mi.library_id
 LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id
 LEFT JOIN metadata_overrides oy ON oy.media_item_id = mi.id AND oy.field_name = 'year'
 WHERE l.type = 'movie' AND mi.missing_since IS NULL
   AND mi.season_id IS NULL AND mi.album_id IS NULL";

// Independent quotas prevent a common genre from displacing the franchise
// or the leads. Cap index walks before joining visibility, even for a viewer
// granted only a tiny fraction of the server. A sparse rail may stay short.
fn push_candidates(b: &mut QueryBuilder<Sqlite>, seed: &MovieSignals) {
    b.push("WITH hits(id) AS (SELECT NULL WHERE 0");
    if let (Some(provider), Some(franchise)) = (&seed.provider, &seed.franchise_id) {
        b.push(
            " UNION ALL SELECT * FROM (SELECT media_item_id FROM media_metadata WHERE provider = ",
        )
        .push_bind(provider.to_owned())
        .push(" AND franchise_id = ")
        .push_bind(franchise.to_owned())
        .push(" ORDER BY year, media_item_id LIMIT 64)");
    }
    for (person, _) in &seed.leads {
        b.push(
            " UNION ALL SELECT * FROM (SELECT media_item_id FROM media_item_cast WHERE person_id = ",
        )
        .push_bind(person.clone())
        .push(" AND billing_order BETWEEN 0 AND 4 ORDER BY billing_order, media_item_id LIMIT 64)");
    }
    for genre in seed.genres.iter().take(8) {
        b.push(
            " UNION ALL SELECT * FROM (SELECT media_item_id FROM media_item_genres WHERE genre_id = ",
        )
        .push_bind(genre.clone())
        .push(" ORDER BY media_item_id DESC LIMIT 96)");
    }
    // Deduplicate once after the limits rather than sorting each lane for a merge union.
    b.push("), candidates AS MATERIALIZED (SELECT DISTINCT id FROM hits)")
        .push(SIGNALS)
        .push(" AND mi.id <> ")
        .push_bind(seed.id.clone());
}

pub async fn related_movies(
    pool: &SqlitePool,
    id: &ItemId,
    allowed: Option<&[LibraryId]>,
    restriction: Option<&ContentRestriction>,
) -> Result<(MovieSignals, Vec<MovieSignals>), ModelError> {
    // Both lookups must see the same identity across a concurrent rematch.
    let mut tx = pool.begin().await?;
    let mut b = QueryBuilder::new("WITH candidates(id) AS (SELECT ");
    b.push_bind(id.clone()).push(")").push(SIGNALS);
    push_visibility_item(&mut b, allowed, restriction);
    let seed = b
        .build_query_as::<MovieSignals>()
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))?;
    let mut b = QueryBuilder::new("");
    push_candidates(&mut b, &seed);
    push_visibility_item(&mut b, allowed, restriction);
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

        let mut b = QueryBuilder::new("EXPLAIN QUERY PLAN ");
        push_candidates(&mut b, &source);
        push_visibility_item(&mut b, None, None);
        let details = b
            .build()
            .fetch_all(&pool)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.get::<String, _>("detail"))
            .collect::<Vec<_>>()
            .join("\n");
        eprintln!("{details}");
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
