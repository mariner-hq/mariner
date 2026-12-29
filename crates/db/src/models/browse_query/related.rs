//! Indexed candidate retrieval for movie affinity. Only summary signals cross
//! the repository boundary; the service ranks before hydrating cards.

use super::repo::push_visibility_item;
use crate::models::error::ModelError;
use crate::models::{EffectiveMetadata, MediaItem, metadata_override};
use crate::{GenreId, ItemId, LibraryId, PersonId, UserId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite};

#[derive(Debug, sqlx::FromRow)]
pub struct TitleSignals<Id> {
    pub id: Id,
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
    pub aliases: std::collections::BTreeMap<String, Vec<String>>,
}

pub type MovieSignals = TitleSignals<ItemId>;

// Inlined at each indexed membership lookup: grants and rating parameters
// bind once, without building a catalog-wide list of visible ids.
fn push_visible(
    b: &mut QueryBuilder<Sqlite>,
    allowed: Option<&[LibraryId]>,
    restriction: Option<&ContentRestriction>,
) {
    b.push(
        "WITH visible(id, country, language) AS NOT MATERIALIZED (
        SELECT mi.id, mm.original_country, mm.original_language FROM media_items mi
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
        CASE WHEN json_extract(mm.movie_match_evidence, '$.provider') = mm.provider
              AND json_extract(mm.movie_match_evidence, '$.key') = mm.provider_id
             THEN json_extract(mm.movie_match_evidence, '$.aliases') ELSE '{}' END AS aliases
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
              CROSS JOIN visible v ON v.id = m.media_item_id
              LEFT JOIN metadata_overrides y ON y.media_item_id = m.media_item_id AND y.field_name = 'year'
              WHERE m.provider = ",
        )
        .push_bind(provider.to_owned())
        .push(" AND m.franchise_id = ")
        .push_bind(franchise.to_owned())
        .push(" ORDER BY COALESCE(CAST(y.override_value AS INTEGER), m.year) ASC NULLS LAST, m.media_item_id LIMIT 64)");
    }
    for (person, _) in &seed.leads {
        b.push(
            " UNION ALL SELECT * FROM (SELECT a.media_item_id FROM media_item_cast a
              CROSS JOIN visible v ON v.id = a.media_item_id WHERE a.person_id = ",
        )
        .push_bind(person.clone())
        .push(" AND a.billing_order BETWEEN 0 AND 4 ORDER BY a.billing_order, a.media_item_id LIMIT 64)");
    }
    push_genres(b, seed);
    // Deduplicate once after the limits rather than sorting each lane for a merge union.
    b.push("), candidates AS MATERIALIZED (SELECT DISTINCT id FROM hits)")
        .push(SIGNALS);
}

// Keep a regional window independent of the newest titles. A slice of
// the same index range is enough; no catalog-wide score or sort.
fn push_genres(b: &mut QueryBuilder<Sqlite>, seed: &MovieSignals) {
    const LANE: &str = "SELECT g.media_item_id FROM media_item_genres g
        CROSS JOIN visible v ON v.id = g.media_item_id WHERE g.genre_id = ";
    let country = seed
        .original_country
        .as_deref()
        .map(str::trim)
        .filter(|s| s.len() == 2 && s.bytes().all(|c| c.is_ascii_alphabetic()));
    let language = seed
        .original_language
        .as_deref()
        .and_then(mariner_types::normalize_language);
    for genre in seed.genres.iter().take(8) {
        b.push(" UNION ALL SELECT * FROM (");
        if country.is_none() && language.is_none() {
            b.push(LANE)
                .push_bind(genre.clone())
                .push(" ORDER BY g.media_item_id DESC LIMIT 96)");
            continue;
        }
        // If the first window exhausted the visible genre, every regional
        // hit is already included. LIMIT 0 skips the second index walk.
        b.push("WITH recent AS MATERIALIZED (")
            .push(LANE)
            .push_bind(genre.clone())
            .push(
                " ORDER BY g.media_item_id DESC LIMIT 64)
                   SELECT * FROM recent UNION ALL SELECT * FROM (",
            );
        b.push(LANE).push_bind(genre.clone());
        if let Some(country) = country {
            b.push(" AND trim(v.country) = ")
                .push_bind(country.to_owned())
                .push(" COLLATE NOCASE");
        } else if let Some(language) = &language {
            // Compare the full base subtag against the same vocabulary as
            // ranking (e.g. Spanish, spa, es-MX), before the lane limit.
            b.push(" AND lower(substr(trim(v.language),1,instr(replace(trim(v.language),'_','-') || '-', '-') - 1)) IN (");
            let mut list = b.separated(", ");
            for alias in mariner_types::language_aliases(language) {
                list.push_bind(alias.to_owned());
            }
            b.push(")");
        }
        b.push(
            " ORDER BY g.media_item_id DESC
                 LIMIT CASE WHEN (SELECT count(*) FROM recent) = 64 THEN 32 ELSE 0 END))",
        );
    }
}

pub async fn related_movies<'a>(
    pool: impl sqlx::Acquire<'a, Database = Sqlite>,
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

/// Request grants and effective ceiling, plus the profile ceiling before a
/// session PIN override. A concurrent change of role or ceiling fails closed.
pub struct TitleAccess<'a> {
    pub user: &'a UserId,
    pub allowed: Option<&'a [LibraryId]>,
    pub restriction: Option<&'a ContentRestriction>,
    pub profile_rating: Option<&'a str>,
}

pub type MovieAccess<'a> = TitleAccess<'a>;

pub(super) fn push_current_access(
    b: &mut QueryBuilder<Sqlite>,
    access: &TitleAccess<'_>,
    library: &'static str,
) {
    b.push(" AND EXISTS (SELECT 1 FROM users u JOIN profiles p ON p.user_id = u.id WHERE u.id = ")
        .push_bind(access.user.clone())
        .push(" AND u.is_admin = ")
        .push_bind(access.allowed.is_none())
        .push(" AND p.max_content_rating IS ")
        .push_bind(access.profile_rating.map(str::to_owned))
        .push(")");
    if access.allowed.is_some() {
        b.push(" AND EXISTS (SELECT 1 FROM user_libraries ul WHERE ul.user_id = ")
            .push_bind(access.user.clone())
            .push(" AND ul.library_id = ")
            .push(library)
            .push(")");
    }
}

#[derive(sqlx::FromRow)]
struct MovieRow {
    #[sqlx(flatten)]
    item: MediaItem,
    favorited: bool,
}

pub struct MovieCard {
    pub item: MediaItem,
    pub metadata: EffectiveMetadata,
    pub favorited: bool,
}

/// Reauthorize the source and winners in the same snapshot that supplies
/// the actual cards, including their overrides and translated fields.
pub async fn visible_movie_cards<'a>(
    pool: impl sqlx::Acquire<'a, Database = Sqlite>,
    source: &ItemId,
    ranked: &[ItemId],
    access: MovieAccess<'_>,
) -> Result<Vec<MovieCard>, ModelError> {
    let mut tx = pool.begin().await?;
    let mut b = QueryBuilder::new("");
    push_visible(&mut b, access.allowed, access.restriction);
    b.push(" AND mi.id IN (").push_bind(source.clone());
    for id in ranked {
        b.push(", ").push_bind(id.clone());
    }
    b.push(")");
    push_current_access(&mut b, &access, "mi.library_id");
    b.push(") SELECT m.*, EXISTS (SELECT 1 FROM user_favorites f WHERE f.user_id = ")
        .push_bind(access.user.clone())
        .push(" AND f.media_item_id = m.id) AS favorited FROM visible v CROSS JOIN media_items m ON m.id = v.id");
    let mut rows = b
        .build_query_as::<MovieRow>()
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(|row| (row.item.id.clone(), row))
        .collect::<std::collections::HashMap<_, _>>();
    if rows.remove(source).is_none() {
        return Err(ModelError::MediaItemNotFound(source.to_string()));
    }
    let ids: Vec<_> = rows.keys().cloned().collect();
    let mut metadata = metadata_override::effective_metadata_batch_on(&mut tx, &ids).await?;
    tx.commit().await?;
    Ok(ranked
        .iter()
        .filter_map(|id| {
            let row = rows.remove(id)?;
            Some(MovieCard {
                item: row.item,
                metadata: metadata.remove(id)?,
                favorited: row.favorited,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_pool;
    use sqlx::{Row, SqlitePool};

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

    #[tokio::test]
    async fn related_movies_dense_restricted_snapshot() {
        use crate::models::{profile, user_library};
        use crate::test_support::{seed_dense_movie_affinity, seed_user, test_db};

        let db = test_db().await;
        seed_dense_movie_affinity(&db).await;
        let user = seed_user(&db.handle, "viewer", false).await;
        let allowed = [LibraryId::parse_str("00000000-0000-4000-8000-000000000000").unwrap()];
        user_library::grant(&db.handle, user.id.clone(), allowed[0].clone())
            .await
            .unwrap();
        let old = profile::find_by_user_id(&db.pool, user.id.clone())
            .await
            .unwrap();
        profile::update_admin(
            &db.pool,
            &db.handle,
            old.id,
            &profile::UpdateAdminProfile {
                display_name: old.display_name,
                kind: old.kind,
                avatar_key: old.avatar_key,
                max_content_rating: Some("PG".into()),
            },
        )
        .await
        .unwrap();
        let ceiling = ContentRestriction::from_max_rating("PG");
        let id = ItemId::parse_str("00000000-0000-4000-8000-000000000001").unwrap();
        for sample in 0..3 {
            let start = std::time::Instant::now();
            let (source, rows) = related_movies(&db.pool, &id, Some(&allowed), Some(&ceiling))
                .await
                .unwrap();
            let retrieval = start.elapsed();
            assert_eq!((source.leads.len(), source.genres.len()), (5, 8));
            let mut ids: Vec<_> = rows.into_iter().map(|row| row.id).collect();
            ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
            assert_eq!(ids.len(), 3);
            let start = std::time::Instant::now();
            let cards = visible_movie_cards(
                &db.pool,
                &id,
                &ids,
                MovieAccess {
                    user: &user.id,
                    allowed: Some(&allowed),
                    restriction: Some(&ceiling),
                    profile_rating: Some("PG"),
                },
            )
            .await
            .unwrap();
            eprintln!(
                "10k dense retrieval: {retrieval:?}, final authorization and hydration: {:?}",
                start.elapsed()
            );
            assert_eq!(
                cards
                    .iter()
                    .map(|c| c.metadata.title.as_str())
                    .collect::<Vec<_>>(),
                ["/2", "/3", "/4"]
            );
            if sample == 0 {
                assert_indexed(&db.pool, &source, Some(&allowed), Some(&ceiling)).await;
            }
        }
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
        // Only the franchise can need a top-k sort, as editorial year
        // overrides are held separately from the membership index.
        assert!(
            details.matches("USE TEMP B-TREE FOR ORDER BY").count() <= 1,
            "{details}"
        );
    }
}
