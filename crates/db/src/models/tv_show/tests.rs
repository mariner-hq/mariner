use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use uuid::Uuid;

use super::*;
use crate::models::{LibraryType, NewTvSeason, TvSeason, media_item};
use crate::test_support;
use crate::{LibraryId, SeasonId, ShowId};

fn now() -> i64 {
    test_support::now_secs()
}

async fn seed_library(handle: &WriteActorHandle) -> LibraryId {
    let lib = test_support::seed_library(handle, "TV Shows", LibraryType::Tv, "").await;
    lib.id
}

#[tokio::test]
async fn insert_and_query_tv_show() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;

    let show = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id.clone(),
            title: "Example Title".to_owned(),
            provider_id: Some("tmdb-tv-123".to_owned()),
            provider: Some("tmdb".to_owned()),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert TV show");

    assert_eq!(show.title, "Example Title");
    assert_eq!(show.library_id, lib_id);
    assert_eq!(show.provider_id.as_deref(), Some("tmdb-tv-123"));
    assert!(Uuid::parse_str(show.id.as_str()).is_ok());

    let found = find_by_id(&pool, show.id.clone())
        .await
        .expect("find_by_id");
    assert_eq!(found.id, show.id);
    assert_eq!(found.title, "Example Title");
}

#[tokio::test]
async fn find_by_id_returns_not_found_for_nonexistent_id() {
    let pool = test_support::test_pool().await;

    let missing = ShowId::new();
    let err = find_by_id(&pool, missing.clone())
        .await
        .expect_err("should fail");
    assert!(
        matches!(&err, ModelError::TvShowNotFound(id) if id == &missing.to_string()),
        "expected TvShowNotFound, got: {err}"
    );
}

#[tokio::test]
async fn find_by_library_id_returns_shows() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;

    let _show_a = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id.clone(),
            title: "Example Title".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show A");

    let _show_b = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id.clone(),
            title: "Second Title".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show B");

    let shows = find_by_library_id(&pool, lib_id)
        .await
        .expect("find_by_library_id");
    assert_eq!(shows.len(), 2);
    assert_eq!(shows[0].title, "Example Title"); // ordered by title
    assert_eq!(shows[1].title, "Second Title");
}

#[tokio::test]
async fn find_by_library_id_returns_empty_when_none() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib_id = seed_library(&db.handle).await;

    let shows = find_by_library_id(&pool, lib_id)
        .await
        .expect("find_by_library_id");
    assert!(shows.is_empty());
}

#[tokio::test]
async fn delete_show_succeeds_when_no_seasons() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;

    let show = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id,
            title: "Example Title".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");

    delete(&db.handle, show.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&pool, show.id)
        .await
        .expect_err("should be gone");
    assert!(matches!(&err, ModelError::TvShowNotFound(_)));
}

#[tokio::test]
async fn delete_show_clears_its_trailers() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;

    let show = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id,
            title: "Trailered Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");

    // Insert a show-level trailer row (the FK is RESTRICT, so deleting the show
    // must clear it first — exercised below).
    db.handle
        .insert(
            WritePriority::Low,
            TableName::TvShowTrailers,
            vec![
                "id",
                "show_id",
                "provider",
                "provider_key",
                "name",
                "url",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(crate::TrailerId::new().to_string()),
                SqlValue::text(show.id.to_string()),
                SqlValue::text("tmdb"),
                SqlValue::text("vid-123"),
                SqlValue::text("Official Trailer"),
                SqlValue::text("https://example.com/trailer.mp4"),
                SqlValue::integer(t),
                SqlValue::integer(t),
            ],
        )
        .await
        .expect("insert show trailer");

    delete(&db.handle, show.id.clone())
        .await
        .expect("delete should succeed even with a trailer row");

    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM tv_show_trailers WHERE show_id = ?1")
            .bind(show.id)
            .fetch_one(&pool)
            .await
            .expect("count trailers");
    assert_eq!(remaining, 0, "show trailers cleared on delete");
}

#[tokio::test]
async fn delete_nonexistent_show_is_noop() {
    let db = test_support::test_db().await;
    delete(&db.handle, ShowId::new())
        .await
        .expect("delete of missing id should be Ok");
}

#[tokio::test]
async fn delete_show_with_seasons_fails() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;

    let show = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id,
            title: "Example Title".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");

    let season = test_support::insert_tv_season(
        &db.handle,
        &crate::models::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    // The delete should fail on the foreign-key constraint.
    let err = delete(&db.handle, show.id.clone())
        .await
        .expect_err("delete should fail");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );

    // The show and season should still exist.
    let found = find_by_id(&pool, show.id).await.expect("show still exists");
    assert_eq!(found.title, "Example Title");

    // Clean up season for test isolation.
    crate::models::tv_season::delete(&db.handle, season.id)
        .await
        .expect("cleanup season");
}

#[tokio::test]
async fn non_ascii_title_identity_uses_shared_normalization() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;
    let new_show = NewTvShow {
        library_id: lib_id.clone(),
        title: "Élite".to_owned(),
        provider_id: None,
        provider: None,
        created_at: t,
        updated_at: t,
    };
    test_support::insert_tv_show(&db.handle, &new_show)
        .await
        .expect("insert Élite");

    // Lookup normalizes with the same Rust rule regardless of caller casing.
    for query in ["élite", "ÉLITE", " Élite "] {
        let found = find_by_title_and_library(&pool, query, lib_id.clone())
            .await
            .expect("find");
        assert!(found.is_some(), "{query:?} must match Élite");
    }

    // A second insert with different Unicode casing collides on `title_key`.
    let duplicate = NewTvShow {
        title: "élite".to_owned(),
        ..new_show
    };
    assert!(
        test_support::insert_tv_show(&db.handle, &duplicate)
            .await
            .is_err(),
        "duplicate normalized title must violate the unique identity index"
    );
}

#[tokio::test]
async fn find_by_title_and_library_is_case_insensitive() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;

    // Insert with mixed case.
    test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id.clone(),
            title: "Example Title".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");

    let found = find_by_title_and_library(&pool, "example title", lib_id.clone())
        .await
        .expect("find");
    assert!(found.is_some(), "should find by lowercase");
    assert_eq!(found.unwrap().title, "Example Title");

    let found = find_by_title_and_library(&pool, "EXAMPLE TITLE", lib_id.clone())
        .await
        .expect("find");
    assert!(found.is_some(), "should find by uppercase");

    // Non-matching title returns None.
    let found = find_by_title_and_library(&pool, "Nonsense", lib_id)
        .await
        .expect("find");
    assert!(found.is_none(), "should not find non-matching title");
}

/// Set a show's `poster_url` via the WriteActor.
async fn set_show_poster(handle: &WriteActorHandle, show_id: &ShowId, poster: &str) {
    handle
        .update(
            WritePriority::Low,
            TableName::TvShows,
            vec!["poster_url"],
            vec![SqlValue::text(poster)],
            vec!["id"],
            vec![SqlValue::text(show_id.to_string())],
        )
        .await
        .expect("set show poster");
}

/// Set a season's `name` and `poster_url`; passing `None` nulls the column to
/// simulate incompleteness.
async fn set_season_metadata(
    handle: &WriteActorHandle,
    season_id: &SeasonId,
    name: Option<&str>,
    poster: Option<&str>,
) {
    handle
        .update(
            WritePriority::Low,
            TableName::TvSeasons,
            vec!["name", "poster_url"],
            vec![
                name.map(SqlValue::text).unwrap_or(SqlValue::null()),
                poster.map(SqlValue::text).unwrap_or(SqlValue::null()),
            ],
            vec!["id"],
            vec![SqlValue::text(season_id.to_string())],
        )
        .await
        .expect("set season metadata");
}

/// Build a present episode linked to `season_id`, so the missing-enrichment
/// predicate can roll episodes up.
async fn insert_episode(
    handle: &WriteActorHandle,
    library_id: &LibraryId,
    season_id: &SeasonId,
    path: &str,
) -> media_item::MediaItem {
    let t = now();
    media_item::insert(
        handle,
        &media_item::NewMediaItem::builder()
            .library_id(library_id.clone())
            .path(path.to_owned())
            .size(1_000_000)
            .mtime(t)
            .season_id(Some(season_id.clone()))
            .episode_number(Some(1))
            .album_id(None)
            .track_number(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert episode")
}

/// Insert a show with a poster and one fully metadata-complete season, so the
/// caller controls only episode-level incompleteness.
async fn seed_show_with_enriched_season(
    handle: &WriteActorHandle,
    lib_id: &LibraryId,
    title: &str,
) -> (TvShow, TvSeason) {
    let t = now();
    let show = test_support::insert_tv_show(
        handle,
        &NewTvShow {
            library_id: lib_id.clone(),
            title: title.to_owned(),
            provider_id: Some("tmdb-tv-1".to_owned()),
            provider: Some("tmdb".to_owned()),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    set_show_poster(handle, &show.id, "https://example.com/poster.jpg").await;

    let season = test_support::insert_tv_season(
        handle,
        &NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: Some("tmdb-s1".to_owned()),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");
    set_season_metadata(
        handle,
        &season.id,
        Some("Season 1"),
        Some("https://example.com/s1.jpg"),
    )
    .await;

    (show, season)
}

/// The show-level missing-enrichment predicate rolls up: no poster, or any present
/// episode with missing / fallback / needs-review metadata counts as missing.
#[tokio::test]
async fn find_missing_metadata_rolls_up_season_and_episode_incompleteness() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let lib_id = seed_library(&db.handle).await;

    // --- Fully-enriched show: poster + complete season + enriched episode. ---
    let (fully_enriched, season_enriched) =
        seed_show_with_enriched_season(&db.handle, &lib_id, "Fully Enriched").await;
    let _ep = insert_episode(
        &db.handle,
        &lib_id,
        &season_enriched.id,
        "/tv/fully/enriched/s01e01.mkv",
    )
    .await;
    test_support::seed_media_metadata(&db.handle, &_ep.id, "Fully Enriched — S1E1").await;

    // --- Show with no poster (scaffolded, never enriched). ---
    let _no_poster = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib_id.clone(),
            title: "No Poster".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");

    // --- Show with a season missing `name` (poster present): tolerated — TVDb ships
    //     null season names and a null must not flag the show as unresolved forever.
    let (_no_season_name, s_no_name) =
        seed_show_with_enriched_season(&db.handle, &lib_id, "Season Missing Name").await;
    set_season_metadata(
        &db.handle,
        &s_no_name.id,
        None,
        Some("https://example.com/sn.jpg"),
    )
    .await;

    // --- Show with a season missing only `poster_url`: deliberately NOT "missing" —
    //     providers routinely omit per-season posters, so completeness is name-only.
    let (season_poster_only, s_no_poster) =
        seed_show_with_enriched_season(&db.handle, &lib_id, "Season Missing Poster").await;
    set_season_metadata(&db.handle, &s_no_poster.id, Some("Season 1"), None).await;

    // --- Show with a present episode lacking a metadata row. ---
    let (_ep_no_meta, s_ep_no_meta) =
        seed_show_with_enriched_season(&db.handle, &lib_id, "Episode No Meta").await;
    insert_episode(
        &db.handle,
        &lib_id,
        &s_ep_no_meta.id,
        "/tv/ep-no-meta/s01e01.mkv",
    )
    .await;

    // --- Show with an episode carrying a bare fallback title. ---
    let (_ep_fallback, s_ep_fallback) =
        seed_show_with_enriched_season(&db.handle, &lib_id, "Episode Fallback").await;
    let fallback_ep = insert_episode(
        &db.handle,
        &lib_id,
        &s_ep_fallback.id,
        "/tv/fallback/s01e01.mkv",
    )
    .await;
    test_support::seed_media_metadata(&db.handle, &fallback_ep.id, "Episode Fallback").await;
    db.handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec!["provider"],
            vec![SqlValue::text("fallback")],
            vec!["media_item_id"],
            vec![SqlValue::text(fallback_ep.id.to_string())],
        )
        .await
        .expect("mark episode fallback");

    // --- Show with an episode flagged needs_review. ---
    let (_ep_review, s_ep_review) =
        seed_show_with_enriched_season(&db.handle, &lib_id, "Episode Needs Review").await;
    let review_ep = insert_episode(
        &db.handle,
        &lib_id,
        &s_ep_review.id,
        "/tv/review/s01e01.mkv",
    )
    .await;
    test_support::seed_media_metadata(&db.handle, &review_ep.id, "Episode Review").await;
    db.handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec!["needs_review"],
            vec![SqlValue::integer(1)],
            vec!["media_item_id"],
            vec![SqlValue::text(review_ep.id.to_string())],
        )
        .await
        .expect("flag episode needs_review");

    let missing = find_missing_metadata(&pool, 50)
        .await
        .expect("find_missing_metadata");
    let ids: std::collections::HashSet<String> = missing.iter().map(|s| s.id.to_string()).collect();

    for title in [
        "No Poster",
        "Episode No Meta",
        "Episode Fallback",
        "Episode Needs Review",
    ] {
        let show = find_by_title_and_library(&pool, title, lib_id.clone())
            .await
            .expect("find show")
            .expect("show exists");
        assert!(
            ids.contains(show.id.as_str()),
            "show '{title}' should be missing enrichment"
        );
    }
    for (label, show_id) in [
        ("fully-enriched show", fully_enriched.id.clone()),
        ("season missing only poster", season_poster_only.id.clone()),
        ("season missing only name", _no_season_name.id.clone()),
    ] {
        assert!(
            !ids.contains(show_id.as_str()),
            "{label} should NOT be missing"
        );
    }

    // The count matches the find result (the predicate is shared).
    let count = count_missing_metadata(&pool)
        .await
        .expect("count_missing_metadata");
    assert_eq!(count as usize, ids.len());

    // Rows carry a per-show reason — the specific gap, not just bucket membership.
    let by_title = |title: &str| {
        missing
            .iter()
            .find(|s| s.title == title)
            .expect("show in missing bucket")
    };
    assert_eq!(by_title("No Poster").reason, "missing poster");
    for title in [
        "Episode No Meta",
        "Episode Fallback",
        "Episode Needs Review",
    ] {
        assert_eq!(
            by_title(title).reason,
            "1 episode without metadata",
            "reason for '{title}'"
        );
    }
}

/// The needs-review / fallback buckets carry their own reasons, and
/// `show_metadata_gaps` reports per-show gaps for the apply endpoint.
#[tokio::test]
async fn health_show_reasons_and_per_show_gaps() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib_id = seed_library(&db.handle).await;

    // Show with one fallback + one needs-review episode → both buckets.
    // (Two seasons so the (season_id, episode_number) unique key allows both
    // episodes — `insert_episode` hardcodes episode_number 1.)
    let (show, season) = seed_show_with_enriched_season(&db.handle, &lib_id, "Reason Show").await;
    let fallback_ep =
        insert_episode(&db.handle, &lib_id, &season.id, "/tv/reasons/s01e01.mkv").await;
    test_support::seed_media_metadata(&db.handle, &fallback_ep.id, "Reason Show").await;
    db.handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec!["provider"],
            vec![SqlValue::text("fallback")],
            vec!["media_item_id"],
            vec![SqlValue::text(fallback_ep.id.to_string())],
        )
        .await
        .expect("mark episode fallback");
    let season2 = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show.id.clone(),
            season_number: 2,
            provider_id: Some("tmdb-s2".to_owned()),
            created_at: now(),
            updated_at: now(),
        },
    )
    .await
    .expect("insert season 2");
    let review_ep =
        insert_episode(&db.handle, &lib_id, &season2.id, "/tv/reasons/s01e02.mkv").await;
    test_support::seed_media_metadata(&db.handle, &review_ep.id, "Reason Show").await;
    db.handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec!["needs_review"],
            vec![SqlValue::integer(1)],
            vec!["media_item_id"],
            vec![SqlValue::text(review_ep.id.to_string())],
        )
        .await
        .expect("flag episode needs_review");

    let review_rows = find_needs_review_shows(&pool, 50)
        .await
        .expect("needs-review rows");
    let r = review_rows
        .iter()
        .find(|s| s.id == show.id)
        .expect("show in needs-review bucket");
    assert_eq!(r.reason, "1 episode flagged for review");

    let fallback_rows = find_fallback_shows(&pool, 50).await.expect("fallback rows");
    let f = fallback_rows
        .iter()
        .find(|s| s.id == show.id)
        .expect("show in fallback bucket");
    assert_eq!(f.reason, "1 episode on filename fallback");

    // Per-show gaps: two incomplete episodes with their paths (the apply
    // endpoint's remaining-gaps report).
    let gaps = show_metadata_gaps(&pool, &show.id, 20)
        .await
        .expect("show gaps");
    assert_eq!(gaps.incomplete_episodes, 2);
    assert_eq!(gaps.incomplete_episode_paths.len(), 2);
    assert!(
        !gaps.missing_poster,
        "enriched show has a poster — only the episodes are incomplete"
    );

    // Nonexistent show → zeroed gaps (the apply endpoint's missing-show case).
    let none = show_metadata_gaps(&pool, &ShowId::new(), 20)
        .await
        .expect("missing show gaps");
    assert_eq!(none.incomplete_episodes, 0);
    assert!(none.incomplete_episode_paths.is_empty());
}

/// After a completed enrichment run, a NEWLY ADDED episode file requeues its show:
/// `find_shows_needing_enrichment[_since]` must react to episode metadata gaps, and
/// the `_since` variant must bound on the new episode's row timestamps.
#[tokio::test]
async fn new_episode_after_enrichment_requeues_the_show_for_rescan() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib_id = seed_library(&db.handle).await;

    // A fully-enriched show: poster + named season + verified episode metadata.
    let (show, season) = seed_show_with_enriched_season(&db.handle, &lib_id, "Rescan Show").await;
    let t0 = now();
    let ep1 = insert_episode(&db.handle, &lib_id, &season.id, "/tv/rescan/s01e01.mkv").await;
    test_support::seed_media_metadata(&db.handle, &ep1.id, "Rescan Show — S1E1").await;

    // Not picked by either predicate — enrichment is complete.
    let need = find_shows_needing_enrichment(&pool, lib_id.clone())
        .await
        .expect("find_shows_needing_enrichment");
    assert!(
        !need.iter().any(|s| s.id == show.id),
        "enriched show must not be re-queued"
    );
    let need_since = find_shows_needing_enrichment_since(&pool, lib_id.clone(), t0)
        .await
        .expect("find_shows_needing_enrichment_since");
    assert!(
        !need_since.iter().any(|s| s.id == show.id),
        "enriched show must not be re-queued by the _since variant"
    );

    // A NEW episode file lands on disk (e.g. an unparseable name that the
    // orchestrator links to the season without any metadata row). The shared
    // `insert_episode` helper hard-codes episode_number=1, so insert S1E2
    // directly (the UNIQUE(season_id, episode_number) constraint forbids a
    // duplicate position).
    let t2 = now();
    let ep2 = media_item::insert(
        &db.handle,
        &media_item::NewMediaItem::builder()
            .library_id(lib_id.clone())
            .path("/tv/rescan/s01e02.mkv".to_owned())
            .size(1_000_000)
            .mtime(t2)
            .season_id(Some(season.id.clone()))
            .episode_number(Some(2))
            .album_id(None)
            .track_number(None)
            .created_at(t2)
            .updated_at(t2)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert second episode");

    // The plain predicate re-queues the show via the episode-metadata EXISTS.
    let need = find_shows_needing_enrichment(&pool, lib_id.clone())
        .await
        .expect("find_shows_needing_enrichment");
    assert!(
        need.iter().any(|s| s.id == show.id),
        "a new unenriched episode must re-queue its show on rescan"
    );

    // The `_since` variant picks it up only when the new episode's rows are
    // within the window.
    let ep2_created = ep2.created_at;
    let need_since = find_shows_needing_enrichment_since(&pool, lib_id.clone(), ep2_created)
        .await
        .expect("find_shows_needing_enrichment_since");
    assert!(
        need_since.iter().any(|s| s.id == show.id),
        "new episode inside the since window must re-queue the show"
    );
    let need_since = find_shows_needing_enrichment_since(&pool, lib_id.clone(), ep2_created + 1)
        .await
        .expect("find_shows_needing_enrichment_since");
    assert!(
        !need_since.iter().any(|s| s.id == show.id),
        "nothing changed inside the window — show must not be re-queued"
    );
}

#[tokio::test]
async fn episode_gap_shows_distinguish_local_and_provider_gaps() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib_id = seed_library(&db.handle).await;
    let (show, season) = seed_show_with_enriched_season(&db.handle, &lib_id, "Gap Show").await;

    let local = insert_episode(&db.handle, &lib_id, &season.id, "/tv/gaps/s01e01.mkv").await;
    test_support::seed_media_metadata(&db.handle, &local.id, "Gap Show").await;
    db.handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec!["provider"],
            vec![SqlValue::text("fallback")],
            vec!["media_item_id"],
            vec![SqlValue::text(local.id.to_string())],
        )
        .await
        .expect("mark fallback");

    db.handle
        .insert(
            WritePriority::Low,
            TableName::ShowProviderEpisodeGaps,
            vec![
                "show_id",
                "season_number",
                "episode_number",
                "name",
                "provider",
                "updated_at",
            ],
            vec![
                SqlValue::text(show.id.as_str()),
                SqlValue::integer(1),
                SqlValue::integer(2),
                SqlValue::text("Provider Only"),
                SqlValue::text("tmdb"),
                SqlValue::integer(now()),
            ],
        )
        .await
        .expect("insert provider gap");

    let (total, rows) = find_episode_gap_shows(&pool, 10)
        .await
        .expect("episode gaps");
    assert_eq!(total, 1);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, show.id);
    assert_eq!(rows[0].unmatched_local, 1);
    assert_eq!(rows[0].provider_only, 1);
    assert_eq!(rows[0].special_gaps, 0);

    let (paths, slots) = episode_gap_details(&pool, &show.id, 20)
        .await
        .expect("gap details");
    assert_eq!(paths, vec!["/tv/gaps/s01e01.mkv".to_owned()]);
    assert_eq!(slots, vec!["1x2".to_owned()]);
}
