use super::model::{
    DueRefreshTarget, MetadataRefreshState, RefreshEntityType, RefreshProviderStats,
};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// The refresh state for one entity, `None` when it has never been refreshed.
pub async fn find_by_entity(
    pool: &SqlitePool,
    entity_type: RefreshEntityType,
    entity_id: &str,
) -> Result<Option<MetadataRefreshState>, ModelError> {
    sqlx::query_as!(
        MetadataRefreshState,
        "SELECT entity_type AS \"entity_type!: RefreshEntityType\", \
                entity_id AS \"entity_id!: String\", \
                provider AS \"provider!: String\", \
                provider_key AS \"provider_key!: String\", \
                last_success_at AS \"last_success_at?: i64\", \
                last_attempt_at AS \"last_attempt_at?: i64\", \
                attempt_count AS \"attempt_count!: i64\", \
                last_error AS \"last_error?: String\", \
                next_attempt_at AS \"next_attempt_at?: i64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM metadata_refresh_state \
         WHERE entity_type = ?1 AND entity_id = ?2",
        entity_type,
        entity_id
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

fn push_due_condition(
    qb: &mut QueryBuilder<Sqlite>,
    provider_column: &str,
    provider_key_column: &str,
    now: i64,
    provider_cutoffs: &[(String, i64)],
) {
    qb.push(" AND (");
    for (index, (provider, cutoff)) in provider_cutoffs.iter().enumerate() {
        if index > 0 {
            qb.push(" OR ");
        }
        qb.push("(LOWER(")
            .push(provider_column)
            .push(") = ")
            .push_bind(provider.clone())
            .push(" AND (s.entity_id IS NULL OR LOWER(s.provider) <> ")
            .push_bind(provider.clone())
            .push(" OR s.provider_key <> ")
            .push(provider_key_column)
            .push(" OR ((s.next_attempt_at IS NULL OR s.next_attempt_at <= ")
            .push_bind(now)
            .push(") AND (s.last_success_at IS NULL OR s.last_success_at <= ")
            .push_bind(*cutoff)
            .push("))))");
    }
    qb.push(")");
}

/// Matched present movies whose stored provider metadata is due for refresh,
/// ordered by id so the caller can page with a keyset cursor.
pub async fn find_due_movies(
    pool: &SqlitePool,
    now: i64,
    provider_cutoffs: &[(String, i64)],
    after_id: Option<&str>,
    limit: i64,
) -> Result<Vec<DueRefreshTarget>, ModelError> {
    if provider_cutoffs.is_empty() {
        return Ok(Vec::new());
    }
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
        "SELECT mi.id AS entity_id, mi.library_id AS library_id, \
                mm.provider AS provider, mm.provider_id AS provider_key, mi.path AS path \
         FROM media_metadata mm \
         JOIN media_items mi ON mi.id = mm.media_item_id \
         JOIN libraries l ON l.id = mi.library_id AND l.type = 'movie' \
         LEFT JOIN metadata_refresh_state s \
             ON s.entity_type = 'movie' AND s.entity_id = mi.id \
         WHERE mi.missing_since IS NULL \
           AND mm.provider IS NOT NULL \
           AND LOWER(mm.provider) NOT IN ('nfo', 'fallback') \
           AND mm.provider_id IS NOT NULL AND TRIM(mm.provider_id) <> '' \
           AND mi.id > ",
    );
    qb.push_bind(after_id.unwrap_or("").to_owned());
    push_due_condition(
        &mut qb,
        "mm.provider",
        "mm.provider_id",
        now,
        provider_cutoffs,
    );
    qb.push(" ORDER BY mi.id LIMIT ").push_bind(limit);
    qb.build_query_as::<DueRefreshTarget>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Matched TV shows whose stored provider metadata is due for refresh,
/// ordered by id so the caller can page with a keyset cursor.
pub async fn find_due_shows(
    pool: &SqlitePool,
    now: i64,
    provider_cutoffs: &[(String, i64)],
    after_id: Option<&str>,
    limit: i64,
) -> Result<Vec<DueRefreshTarget>, ModelError> {
    if provider_cutoffs.is_empty() {
        return Ok(Vec::new());
    }
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
        "SELECT ts.id AS entity_id, ts.library_id AS library_id, \
                ts.provider AS provider, ts.provider_id AS provider_key, '' AS path \
         FROM tv_shows ts \
         LEFT JOIN metadata_refresh_state s \
             ON s.entity_type = 'show' AND s.entity_id = ts.id \
         WHERE ts.provider IS NOT NULL \
           AND LOWER(ts.provider) NOT IN ('nfo', 'fallback') \
           AND ts.provider_id IS NOT NULL AND TRIM(ts.provider_id) <> '' \
           AND ts.id > ",
    );
    qb.push_bind(after_id.unwrap_or("").to_owned());
    push_due_condition(
        &mut qb,
        "ts.provider",
        "ts.provider_id",
        now,
        provider_cutoffs,
    );
    qb.push(" ORDER BY ts.id LIMIT ").push_bind(limit);
    qb.build_query_as::<DueRefreshTarget>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The most recently updated refresh-state rows (successes and failures), for
/// the admin status surface.
pub async fn list_recent(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<MetadataRefreshState>, ModelError> {
    sqlx::query_as!(
        MetadataRefreshState,
        "SELECT entity_type AS \"entity_type!: RefreshEntityType\", \
                entity_id AS \"entity_id!: String\", \
                provider AS \"provider!: String\", \
                provider_key AS \"provider_key!: String\", \
                last_success_at AS \"last_success_at?: i64\", \
                last_attempt_at AS \"last_attempt_at?: i64\", \
                attempt_count AS \"attempt_count!: i64\", \
                last_error AS \"last_error?: String\", \
                next_attempt_at AS \"next_attempt_at?: i64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM metadata_refresh_state \
         ORDER BY updated_at DESC, entity_id DESC LIMIT ?1",
        limit
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Aggregate tracked/failed/oldest/newest refresh counts grouped by provider.
pub async fn provider_stats(pool: &SqlitePool) -> Result<Vec<RefreshProviderStats>, ModelError> {
    sqlx::query_as!(
        RefreshProviderStats,
        "SELECT provider AS \"provider!: String\", \
                COUNT(*) AS \"tracked!: i64\", \
                COALESCE(SUM(CASE WHEN attempt_count > 0 THEN 1 ELSE 0 END), 0) AS \"failed!: i64\", \
                MIN(last_success_at) AS \"oldest_refreshed_at?: i64\", \
                MAX(last_success_at) AS \"newest_refreshed_at?: i64\" \
         FROM metadata_refresh_state \
         GROUP BY provider \
         ORDER BY provider",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Remove every refresh-state row for one entity (polymorphic table, no FK).
pub async fn delete_for_entity(
    write_actor: &WriteActorHandle,
    entity_type: RefreshEntityType,
    entity_id: &str,
) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::MetadataRefreshState,
            vec!["entity_type", "entity_id"],
            vec![
                SqlValue::text(entity_type.as_str()),
                SqlValue::text(entity_id),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

pub fn movie_ref(id: &crate::ItemId) -> String {
    id.to_string()
}

pub fn show_ref(id: &crate::ShowId) -> String {
    id.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;

    #[tokio::test]
    async fn due_movies_pages_oldest_and_excludes_fresh_and_nfo_rows() {
        use crate::write_actor::{SqlValue, TableName, WritePriority};
        let db = test_support::test_db().await;
        let lib =
            test_support::seed_library(&db.handle, "Movies", crate::models::LibraryType::Movie, "")
                .await;
        let now = 2_000_000_000_i64;
        async fn make_item(
            handle: &crate::write_actor::WriteActorHandle,
            library_id: &crate::LibraryId,
            path: &str,
        ) -> crate::models::media_item::MediaItem {
            crate::models::media_item::insert(
                handle,
                &crate::models::NewMediaItem::builder()
                    .library_id(library_id.clone())
                    .path(path.to_owned())
                    .size(1)
                    .mtime(1)
                    .season_id(None)
                    .episode_number(None)
                    .album_id(None)
                    .track_number(None)
                    .created_at(1)
                    .updated_at(1)
                    .build()
                    .expect("valid item"),
            )
            .await
            .expect("insert item")
        }
        let a = make_item(&db.handle, &lib.id, "/movies/a.mkv").await;
        let b = make_item(&db.handle, &lib.id, "/movies/b.mkv").await;
        let nfo = make_item(&db.handle, &lib.id, "/movies/nfo.mkv").await;
        for (item, provider, provider_id) in [
            (&a, "tmdb", Some("tmdb-movie-1")),
            (&b, "tmdb", Some("tmdb-movie-2")),
            (&nfo, "nfo", None),
        ] {
            test_support::insert_media_metadata(
                &db.handle,
                &crate::models::NewMediaMetadata::builder()
                    .media_item_id(item.id.clone())
                    .title("Title".to_owned())
                    .provider(Some(provider.to_owned()))
                    .provider_id(provider_id.map(str::to_owned))
                    .created_at(now)
                    .updated_at(now)
                    .build()
                    .expect("metadata"),
            )
            .await
            .expect("insert metadata");
        }
        // Fresh state row for b: not due.
        db.handle
            .insert(
                WritePriority::Low,
                TableName::MetadataRefreshState,
                vec![
                    "entity_type",
                    "entity_id",
                    "provider",
                    "provider_key",
                    "last_success_at",
                    "last_attempt_at",
                    "attempt_count",
                    "created_at",
                    "updated_at",
                ],
                vec![
                    SqlValue::text("movie"),
                    SqlValue::text(b.id.to_string()),
                    SqlValue::text("tmdb"),
                    SqlValue::text("tmdb-movie-2"),
                    SqlValue::integer(now),
                    SqlValue::integer(now),
                    SqlValue::integer(0),
                    SqlValue::integer(now),
                    SqlValue::integer(now),
                ],
            )
            .await
            .expect("insert state");

        let cutoff = now - 150 * 86_400;
        let due = find_due_movies(&db.pool, now, &[("tmdb".to_owned(), cutoff)], None, 10)
            .await
            .expect("due");
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].entity_id, a.id.to_string());

        let next = find_due_movies(
            &db.pool,
            now,
            &[("tmdb".to_owned(), cutoff)],
            Some(&due[0].entity_id),
            10,
        )
        .await
        .expect("next page");
        assert!(next.is_empty());
    }
}
