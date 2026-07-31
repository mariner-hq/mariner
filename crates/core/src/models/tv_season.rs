use crate::domain::{SeasonId, ShowId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// A season belonging to a TV show.
/// Links to a show via `show_id`. Season numbers are unique within a show.
///
/// The provider (TMDb, TVDb, etc.) is inherited from the parent `TvShow` —
/// this table stores only the provider-specific season identifier.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct TvSeason {
    pub id: SeasonId,
    pub show_id: ShowId,
    pub season_number: i64,
    pub provider_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new TV season row.
#[derive(Debug, Clone)]
pub struct NewTvSeason {
    pub show_id: ShowId,
    pub season_number: i64,
    pub provider_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Insert a new TV season and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewTvSeason) -> Result<TvSeason, ModelError> {
    sqlx::query_as::<_, TvSeason>(
        "INSERT INTO tv_seasons (show_id, season_number, provider_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         RETURNING id, show_id, season_number, provider_id, created_at, updated_at",
    )
    .bind(new.show_id)
    .bind(new.season_number)
    .bind(&new.provider_id)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a TV season by its id.
pub async fn find_by_id(pool: &SqlitePool, id: SeasonId) -> Result<TvSeason, ModelError> {
    sqlx::query_as::<_, TvSeason>(
        "SELECT id, show_id, season_number, provider_id, created_at, updated_at \
         FROM tv_seasons WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::TvSeasonNotFound(id.to_string()))
}

/// Find all seasons belonging to a show, ordered by season_number.
pub async fn find_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<TvSeason>, ModelError> {
    sqlx::query_as::<_, TvSeason>(
        "SELECT id, show_id, season_number, provider_id, created_at, updated_at \
         FROM tv_seasons WHERE show_id = ?1 ORDER BY season_number",
    )
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete a TV season by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the season still has linked media_items — `ON DELETE RESTRICT`).
pub async fn delete(pool: &SqlitePool, id: SeasonId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM tv_seasons WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{SeasonId, ShowId};
    use crate::models::{library, tv_show, LibraryType, NewLibrary, NewTvShow};
    use crate::test_support;

    fn now() -> i64 {
        test_support::now_secs()
    }

    async fn seed_show(pool: &SqlitePool) -> ShowId {
        let lib = library::insert(
            pool,
            &NewLibrary {
                name: "TV Shows".to_owned(),
                r#type: LibraryType::Tv,
                created_at: now(),
                updated_at: now(),
            },
        )
        .await
        .expect("seed library");

        let show = tv_show::insert(
            pool,
            &NewTvShow {
                library_id: lib.id,
                title: "Breaking Bad".to_owned(),
                provider_id: None,
                provider: None,
                created_at: now(),
                updated_at: now(),
            },
        )
        .await
        .expect("seed show");
        show.id
    }

    #[tokio::test]
    async fn insert_and_query_tv_season() {
        let pool = test_support::test_pool().await;
        let t = now();
        let show_id = seed_show(&pool).await;

        let season = insert(
            &pool,
            &NewTvSeason {
                show_id,
                season_number: 1,
                provider_id: Some("tmdb-tv-123-s1".to_owned()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        assert_eq!(season.show_id, show_id);
        assert_eq!(season.season_number, 1);
        assert!(season.id > SeasonId(0));

        let found = find_by_id(&pool, season.id).await.expect("find_by_id");
        assert_eq!(found.id, season.id);
        assert_eq!(found.season_number, 1);
    }

    #[tokio::test]
    async fn duplicate_season_number_in_same_show_is_rejected() {
        let pool = test_support::test_pool().await;
        let t = now();
        let show_id = seed_show(&pool).await;

        insert(
            &pool,
            &NewTvSeason {
                show_id,
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("first insert");

        let err = insert(
            &pool,
            &NewTvSeason {
                show_id,
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect_err("duplicate season number should be rejected");

        assert!(
            matches!(&err, ModelError::DatabaseError(msg) if msg.contains("UNIQUE")),
            "expected DatabaseError with UNIQUE violation, got: {err:?}"
        );
    }

    #[tokio::test]
    async fn same_season_number_different_shows_is_allowed() {
        let pool = test_support::test_pool().await;
        let t = now();
        let show_a_id = seed_show(&pool).await;

        // Get the library_id from the first show and create a second show there.
        let show_a = tv_show::find_by_id(&pool, show_a_id)
            .await
            .expect("find show a");

        let show_b = tv_show::insert(
            &pool,
            &NewTvShow {
                library_id: show_a.library_id,
                title: "Better Call Saul".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show B");

        insert(
            &pool,
            &NewTvSeason {
                show_id: show_a_id,
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("season 1 in show A");

        insert(
            &pool,
            &NewTvSeason {
                show_id: show_b.id,
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("season 1 in show B (allowed)");
    }

    #[tokio::test]
    async fn find_by_id_returns_not_found_for_nonexistent_id() {
        let pool = test_support::test_pool().await;

        let err = find_by_id(&pool, SeasonId(9999))
            .await
            .expect_err("should fail");
        assert!(
            matches!(&err, ModelError::TvSeasonNotFound(id) if id == "9999"),
            "expected TvSeasonNotFound(\"9999\"), got: {err}"
        );
    }

    #[tokio::test]
    async fn find_by_show_id_returns_seasons_ordered() {
        let pool = test_support::test_pool().await;
        let t = now();
        let show_id = seed_show(&pool).await;

        insert(
            &pool,
            &NewTvSeason {
                show_id,
                season_number: 2,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("season 2");

        insert(
            &pool,
            &NewTvSeason {
                show_id,
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("season 1");

        let seasons = find_by_show_id(&pool, show_id)
            .await
            .expect("find_by_show_id");
        assert_eq!(seasons.len(), 2);
        assert_eq!(seasons[0].season_number, 1);
        assert_eq!(seasons[1].season_number, 2);
    }

    #[tokio::test]
    async fn find_by_show_id_returns_empty_when_none() {
        let pool = test_support::test_pool().await;
        let show_id = seed_show(&pool).await;

        let seasons = find_by_show_id(&pool, show_id)
            .await
            .expect("find_by_show_id");
        assert!(seasons.is_empty());
    }

    #[tokio::test]
    async fn delete_season_succeeds_when_no_media_items() {
        let pool = test_support::test_pool().await;
        let t = now();
        let show_id = seed_show(&pool).await;

        let season = insert(
            &pool,
            &NewTvSeason {
                show_id,
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        delete(&pool, season.id)
            .await
            .expect("delete should succeed");

        let err = find_by_id(&pool, season.id)
            .await
            .expect_err("should be gone");
        assert!(matches!(&err, ModelError::TvSeasonNotFound(_)));
    }

    #[tokio::test]
    async fn delete_nonexistent_season_is_noop() {
        let pool = test_support::test_pool().await;
        delete(&pool, SeasonId(9999))
            .await
            .expect("delete of missing id should be Ok");
    }

    #[tokio::test]
    async fn delete_season_with_linked_media_items_fails() {
        let pool = test_support::test_pool().await;
        let t = now();
        let show_id = seed_show(&pool).await;

        let season = insert(
            &pool,
            &NewTvSeason {
                show_id,
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        // Link a media item to the season.
        let lib_id = {
            let show = tv_show::find_by_id(&pool, show_id)
                .await
                .expect("find show");
            show.library_id
        };

        let _item = crate::models::media_item::insert(
            &pool,
            &crate::models::NewMediaItem {
                library_id: lib_id,
                path: "/tv/breaking_bad/s01e01.mkv".to_owned(),
                size: 1_000_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
                season_id: Some(season.id),
                episode_number: Some(1),
                album_id: None,
                track_number: None,
            },
        )
        .await
        .expect("insert media item");

        // Attempt to delete the season — should fail with FK constraint.
        let err = delete(&pool, season.id)
            .await
            .expect_err("delete should fail");

        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("foreign") || msg.contains("constraint"),
            "expected foreign key constraint error, got: {err}"
        );

        // The season should still exist.
        let found = find_by_id(&pool, season.id)
            .await
            .expect("season still exists");
        assert_eq!(found.season_number, 1);
    }
}
