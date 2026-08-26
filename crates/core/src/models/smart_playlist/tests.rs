//! Repository tests for smart playlists.
//!
//! Covers the named acceptance criteria: AND-combination, watched-state
//! reflected on the very next read (not materialized), clean empty results,
//! and create-time rejection of unknown rule fields. Plus the multi-value
//! genre no-duplicates trap, the sliding added-within-days window, NULL
//! exclusion semantics, library-type/title rules, and result sorting.

use super::model::*;
use super::repo::*;
use crate::domain::{ItemId, LibraryId, UserId};
use crate::models::genre;
use crate::models::library::{Library, LibraryType};
use crate::models::media_item::{self, NewMediaItem};
use crate::models::media_metadata::NewMediaMetadata;
use crate::models::playback_state::{self, UpsertPlaybackState};

use crate::models::{Genre, MediaItem, ModelError, NewGenre, NewMediaItemGenre, User};
use crate::parental::ContentRestriction;
use crate::test_support;
use crate::test_support::{now_secs, test_db};
use serde_json::json;
use sqlx::SqlitePool;

const DAY: i64 = 86_400;

async fn seed_library(
    handle: &crate::write_actor::WriteActorHandle,
    name: &str,
    type_: LibraryType,
) -> Library {
    test_support::seed_library(handle, name, type_, "").await
}

async fn seed_item(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: LibraryId,
    path: &str,
    created_at: i64,
) -> MediaItem {
    media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(library_id)
            .path(path.to_owned())
            .size(1024)
            .mtime(created_at)
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(created_at)
            .updated_at(created_at)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("seed item")
}

async fn seed_metadata(
    handle: &crate::write_actor::WriteActorHandle,
    _pool: &SqlitePool,
    item_id: ItemId,
    title: &str,
    year: Option<i64>,
    rating: Option<f64>,
) {
    let t = now_secs();
    test_support::insert_media_metadata(
        handle,
        &NewMediaMetadata::builder()
            .media_item_id(item_id)
            .title(title.to_owned())
            .year(year)
            .runtime(Some(120))
            .overview(Some("Test overview".to_owned()))
            .poster_url(None)
            .provider_id(None)
            .provider(None)
            .release_date(None)
            .vote_average(rating)
            .vote_count(None)
            .content_rating(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("seed metadata");
}

async fn tag_genre(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    item_id: ItemId,
    name: &str,
) -> Genre {
    let t = now_secs();
    let genre = match genre::find_by_name(pool, name).await.expect("find genre") {
        Some(existing) => existing,
        None => test_support::insert_genre(
            handle,
            &NewGenre {
                name: name.to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed genre"),
    };
    test_support::tag_genre(
        handle,
        &NewMediaItemGenre {
            media_item_id: item_id,
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag item");
    genre
}

async fn seed_owner(handle: &crate::write_actor::WriteActorHandle) -> User {
    let t = now_secs();
    test_support::seed_user(handle, &format!("owner-{t}"), false).await
}

async fn seed_playlist(
    handle: &crate::write_actor::WriteActorHandle,
    owner: UserId,
    name: &str,
    rules: serde_json::Value,
    sort_order: Option<&str>,
) -> SmartPlaylist {
    let t = now_secs();
    insert(
        handle,
        &NewSmartPlaylist::builder()
            .owner_user_id(owner)
            .name(name.to_owned())
            .rules(rules)
            .sort_order(sort_order.map(str::to_owned))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewSmartPlaylist"),
    )
    .await
    .expect("seed playlist")
}

fn genre_in(values: &[&str]) -> SmartPlaylistRule {
    SmartPlaylistRule::Genre {
        operator: GenreOperator::In,
        value: values.iter().map(|s| s.to_string()).collect(),
    }
}

fn genre_not_in(values: &[&str]) -> SmartPlaylistRule {
    SmartPlaylistRule::Genre {
        operator: GenreOperator::NotIn,
        value: values.iter().map(|s| s.to_string()).collect(),
    }
}

fn year_rule(op: ComparisonOperator, value: i64) -> SmartPlaylistRule {
    SmartPlaylistRule::Year {
        operator: op,
        value,
    }
}

fn filter<'a>(rules: &'a [SmartPlaylistRule], owner: UserId, now: i64) -> SmartPlaylistFilter<'a> {
    SmartPlaylistFilter {
        rules,
        owner_user_id: owner,
        now,
    }
}

async fn evaluate(
    pool: &SqlitePool,
    rules: &[SmartPlaylistRule],
    owner: UserId,
    now: i64,
    sort: SmartPlaylistSort,
) -> (Vec<MediaItem>, i64) {
    let params = EvaluateSmartPlaylistParams {
        filter: filter(rules, owner, now),
        sort,
        offset: 0,
        limit: 20,
    };
    let items = find_matching_items(pool, &params, None)
        .await
        .expect("matching items");
    let total = count_matching_items(pool, &params.filter, None)
        .await
        .expect("count matching items");
    (items, total)
}

#[tokio::test]
async fn insert_and_find_round_trip_preserves_rules_json() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let rules = json!([
        {"field": "watched", "value": false},
        {"field": "year", "operator": "gte", "value": 2000}
    ]);
    let playlist = seed_playlist(
        &db.handle,
        owner.id.clone(),
        "Unwatched 2000s",
        rules.clone(),
        Some("rating_desc"),
    )
    .await;

    let found = find_by_id(&pool, playlist.id).await.expect("find by id");
    assert_eq!(found.name, "Unwatched 2000s");
    assert_eq!(found.owner_user_id, owner.id);
    assert_eq!(found.rules.0, rules, "stored rules JSON must round-trip");
    assert_eq!(found.sort_order.as_deref(), Some("rating_desc"));
}

#[tokio::test]
async fn find_by_owner_id_lists_newest_first() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let older = insert(
        &db.handle,
        &NewSmartPlaylist::builder()
            .owner_user_id(owner.id.clone())
            .name("Older".to_owned())
            .rules(json!([]))
            .sort_order(None)
            .created_at(t - 100)
            .updated_at(t - 100)
            .build()
            .expect("valid"),
    )
    .await
    .expect("insert older");
    let newer = insert(
        &db.handle,
        &NewSmartPlaylist::builder()
            .owner_user_id(owner.id.clone())
            .name("Newer".to_owned())
            .rules(json!([]))
            .sort_order(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid"),
    )
    .await
    .expect("insert newer");

    let list = find_by_owner_id(&pool, owner.id.clone())
        .await
        .expect("list");
    assert_eq!(
        list.iter().map(|p| p.id.clone()).collect::<Vec<_>>(),
        vec![newer.id, older.id]
    );
}

#[tokio::test]
async fn update_replaces_name_rules_and_sort() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let playlist = seed_playlist(
        &db.handle,
        owner.id.clone(),
        "Before",
        json!([{"field":"watched","value":false}]),
        None,
    )
    .await;
    let t = now_secs();

    let new_rules = json!([{"field": "library_type", "operator": "eq", "value": "movie"}]);
    let updated = update(
        &pool,
        &db.handle,
        playlist.id,
        "After",
        &sqlx::types::Json(new_rules.clone()),
        Some("year_desc"),
        t + 1,
    )
    .await
    .expect("update");

    assert_eq!(updated.name, "After");
    assert_eq!(updated.rules.0, new_rules);
    assert_eq!(updated.sort_order.as_deref(), Some("year_desc"));
    assert_eq!(updated.updated_at, t + 1);
    assert_eq!(
        updated.created_at, playlist.created_at,
        "created_at preserved"
    );
}

#[tokio::test]
async fn delete_removes_playlist_and_errors_when_missing() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let playlist = seed_playlist(&db.handle, owner.id, "Doomed", json!([]), None).await;

    delete(&db.handle, playlist.id.clone())
        .await
        .expect("delete");
    let missing = find_by_id(&pool, playlist.id.clone()).await;
    assert!(matches!(missing, Err(ModelError::SmartPlaylistNotFound(_))));

    let again = delete(&db.handle, playlist.id).await;
    assert!(matches!(again, Err(ModelError::SmartPlaylistNotFound(_))));
}

#[tokio::test]
async fn builder_rejects_empty_name() {
    let owner = UserId::new();
    let err = NewSmartPlaylist::builder()
        .owner_user_id(owner)
        .name("   ".to_owned())
        .rules(json!([]))
        .sort_order(None)
        .created_at(1)
        .updated_at(1)
        .build();
    assert!(matches!(err, Err(ModelError::InvalidModel(_))));
}

#[tokio::test]
async fn multiple_rules_apply_as_and() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

    let die_hard = seed_item(&db.handle, lib.id.clone(), "/movies/die-hard.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        die_hard.id.clone(),
        "Die Hard",
        Some(1988),
        None,
    )
    .await;
    tag_genre(&db.handle, &pool, die_hard.id.clone(), "action").await;

    let gladiator = seed_item(&db.handle, lib.id.clone(), "/movies/gladiator.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        gladiator.id.clone(),
        "Gladiator",
        Some(2000),
        None,
    )
    .await;
    tag_genre(&db.handle, &pool, gladiator.id.clone(), "action").await;

    let titanic = seed_item(&db.handle, lib.id.clone(), "/movies/titanic.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        titanic.id.clone(),
        "Titanic",
        Some(1997),
        None,
    )
    .await;
    tag_genre(&db.handle, &pool, titanic.id.clone(), "romance").await;

    // genre = action AND year >= 2000 → only Gladiator.
    let rules = [
        genre_in(&["action"]),
        year_rule(ComparisonOperator::Gte, 2000),
    ];
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id.clone(),
        t,
        SmartPlaylistSort::AddedDesc,
    )
    .await;

    assert_eq!(total, 1);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, gladiator.id);
}

#[tokio::test]
async fn empty_result_returns_cleanly_not_an_error() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
    let item = seed_item(&db.handle, lib.id.clone(), "/movies/one.mkv", t).await;
    seed_metadata(&db.handle, &pool, item.id.clone(), "One", Some(1990), None).await;

    let rules = [year_rule(ComparisonOperator::Gte, 3000)];
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id.clone(),
        t,
        SmartPlaylistSort::AddedDesc,
    )
    .await;

    assert_eq!(total, 0);
    assert!(items.is_empty(), "no-match evaluation must not error");
}

#[tokio::test]
async fn watched_state_reflects_update_on_the_very_next_read() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

    let a = seed_item(&db.handle, lib.id.clone(), "/movies/a.mkv", t).await;
    seed_metadata(&db.handle, &pool, a.id.clone(), "Movie A", Some(2000), None).await;
    let b = seed_item(&db.handle, lib.id.clone(), "/movies/b.mkv", t).await;
    seed_metadata(&db.handle, &pool, b.id.clone(), "Movie B", Some(2001), None).await;

    let unwatched = [SmartPlaylistRule::Watched { value: false }];
    let (_items, total) = evaluate(
        &pool,
        &unwatched,
        owner.id.clone(),
        t,
        SmartPlaylistSort::AddedDesc,
    )
    .await;
    assert_eq!(total, 2, "both movies start unwatched");

    // Finish Movie A (position >= 95% flips completed).
    playback_state::upsert(
        &pool,
        &db.handle,
        &UpsertPlaybackState {
            user_id: owner.id.clone(),
            media_item_id: a.id.clone(),
            position_seconds: 114.0,
            duration_seconds: 120.0,
            completed: true,
            updated_at: t + 1,
        },
    )
    .await
    .expect("mark watched");

    // The very next read must drop A — proves evaluation is not materialized.
    let (items, total) = evaluate(
        &pool,
        &unwatched,
        owner.id.clone(),
        t + 1,
        SmartPlaylistSort::AddedDesc,
    )
    .await;
    assert_eq!(total, 1);
    assert_eq!(items[0].id, b.id);

    // And the inverse playlist (watched) picks up exactly A.
    let watched = [SmartPlaylistRule::Watched { value: true }];
    let (items, total) = evaluate(
        &pool,
        &watched,
        owner.id.clone(),
        t + 1,
        SmartPlaylistSort::AddedDesc,
    )
    .await;
    assert_eq!(total, 1);
    assert_eq!(items[0].id, a.id);
}

#[tokio::test]
async fn genre_multi_value_returns_each_item_once() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
    let item = seed_item(&db.handle, lib.id.clone(), "/movies/both.mkv", t).await;
    seed_metadata(&db.handle, &pool, item.id.clone(), "Both", Some(2010), None).await;
    tag_genre(&db.handle, &pool, item.id.clone(), "action").await;
    tag_genre(&db.handle, &pool, item.id.clone(), "comedy").await;

    // "Action OR Comedy" via an array value on one field.
    let rules = [genre_in(&["action", "comedy"])];
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id.clone(),
        t,
        SmartPlaylistSort::AddedDesc,
    )
    .await;

    assert_eq!(
        total, 1,
        "an item tagged with two matching genres appears once"
    );
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, item.id);
}

/// Stored genre names keep the provider's original case ("Action"), while
/// rule values are lowercased at create time ("action"). Evaluation must
/// compare case-insensitively — regression test for the LOWER() fetch-side
/// normalization.
#[tokio::test]
async fn genre_rule_matches_provider_case_names() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
    let item = seed_item(&db.handle, lib.id.clone(), "/movies/die-hard.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        item.id.clone(),
        "Die Hard",
        Some(1988),
        None,
    )
    .await;
    // Provider-shaped stored name: original case.
    tag_genre(&db.handle, &pool, item.id.clone(), "Action").await;

    // Create-time normalization lowercases the rule value.
    let rules = [genre_in(&["action"])];
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id.clone(),
        t,
        SmartPlaylistSort::AddedDesc,
    )
    .await;

    assert_eq!(
        total, 1,
        "lowercased rule must match the original-case stored name"
    );
    assert_eq!(items[0].id, item.id);
}

/// Genre-rule values are normalized with the same function as genre names
/// (`util::normalize_genre_name`), so a legacy hyphenated rule value
/// ("Science-Fiction", as stored before value normalization existed) matches
/// the canonical "Science Fiction" row — evaluation re-normalizes both sides
/// to "science fiction" and filters by genre id.
#[tokio::test]
async fn genre_rule_matches_legacy_hyphenated_value_against_canonical_row() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
    let item = seed_item(&db.handle, lib.id.clone(), "/movies/scifi.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        item.id.clone(),
        "Sci-Fi Flick",
        Some(2019),
        None,
    )
    .await;
    tag_genre(&db.handle, &pool, item.id.clone(), "Science Fiction").await;

    // Un-normalized rule value (bypasses validate_and_normalize on purpose).
    let rules = [genre_in(&["Science-Fiction"])];
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id.clone(),
        t,
        SmartPlaylistSort::AddedDesc,
    )
    .await;

    assert_eq!(total, 1, "hyphenated rule value must match canonical row");
    assert_eq!(items[0].id, item.id);
}

/// A rule matches every genre row whose normalized name agrees — including a
/// legacy duplicate row with a different spelling ("Science-Fiction" created
/// before the write path's normalized dedup). Both tagged items surface for
/// one "science fiction" rule.
#[tokio::test]
async fn genre_rule_matches_legacy_duplicate_spelling_rows() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

    let canonical = seed_item(&db.handle, lib.id.clone(), "/movies/canonical.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        canonical.id.clone(),
        "Canonical",
        Some(2019),
        None,
    )
    .await;
    tag_genre(&db.handle, &pool, canonical.id.clone(), "Science Fiction").await;

    let legacy = seed_item(&db.handle, lib.id.clone(), "/movies/legacy.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        legacy.id.clone(),
        "Legacy",
        Some(2020),
        None,
    )
    .await;
    tag_genre(&db.handle, &pool, legacy.id.clone(), "Science-Fiction").await;

    let rules = [genre_in(&["science fiction"])];
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id.clone(),
        t,
        SmartPlaylistSort::AddedDesc,
    )
    .await;

    assert_eq!(
        total, 2,
        "one rule matches both spellings of the same genre"
    );
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert!(ids.contains(&canonical.id.as_str()));
    assert!(ids.contains(&legacy.id.as_str()));
}

#[tokio::test]
async fn genre_not_in_excludes_matching_items() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

    let action = seed_item(&db.handle, lib.id.clone(), "/movies/action.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        action.id.clone(),
        "Action Flick",
        Some(2005),
        None,
    )
    .await;
    tag_genre(&db.handle, &pool, action.id.clone(), "action").await;
    let comedy = seed_item(&db.handle, lib.id.clone(), "/movies/comedy.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        comedy.id.clone(),
        "Comedy Flick",
        Some(2006),
        None,
    )
    .await;
    tag_genre(&db.handle, &pool, comedy.id.clone(), "comedy").await;

    let rules = [genre_not_in(&["comedy"])];
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id.clone(),
        t,
        SmartPlaylistSort::AddedDesc,
    )
    .await;

    assert_eq!(total, 1);
    assert_eq!(items[0].id, action.id);
}

#[tokio::test]
async fn added_within_days_is_a_sliding_window() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let now = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

    let fresh = seed_item(
        &db.handle,
        lib.id.clone(),
        "/movies/fresh.mkv",
        now - 29 * DAY,
    )
    .await;
    seed_metadata(
        &db.handle,
        &pool,
        fresh.id.clone(),
        "Fresh",
        Some(2024),
        None,
    )
    .await;
    let stale = seed_item(
        &db.handle,
        lib.id.clone(),
        "/movies/stale.mkv",
        now - 31 * DAY,
    )
    .await;
    seed_metadata(
        &db.handle,
        &pool,
        stale.id.clone(),
        "Stale",
        Some(2023),
        None,
    )
    .await;

    let rules = [SmartPlaylistRule::AddedWithinDays { value: 30 }];
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id.clone(),
        now,
        SmartPlaylistSort::AddedDesc,
    )
    .await;
    assert_eq!(
        total, 1,
        "only the item added within the last 30 days matches"
    );
    assert_eq!(items[0].id, fresh.id);

    // Two days later the window has slid — the same playlist now matches nothing.
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id.clone(),
        now + 2 * DAY,
        SmartPlaylistSort::AddedDesc,
    )
    .await;
    assert_eq!(
        total, 0,
        "the window slides with read time — never a fixed date"
    );
    assert!(items.is_empty());
}

#[tokio::test]
async fn null_year_is_excluded_from_year_rules() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

    let no_year = seed_item(&db.handle, lib.id.clone(), "/movies/noyear.mkv", t).await;
    seed_metadata(&db.handle, &pool, no_year.id.clone(), "No Year", None, None).await;
    let with_year = seed_item(&db.handle, lib.id.clone(), "/movies/withyear.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        with_year.id.clone(),
        "With Year",
        Some(2010),
        None,
    )
    .await;

    let rules = [year_rule(ComparisonOperator::Gte, 2000)];
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id.clone(),
        t,
        SmartPlaylistSort::AddedDesc,
    )
    .await;

    assert_eq!(total, 1, "NULL year never matches a comparison rule");
    assert_eq!(items[0].id, with_year.id);
}

#[tokio::test]
async fn library_type_rule_filters_by_library() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let movie_lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
    let music_lib = seed_library(&db.handle, "Music", LibraryType::Music).await;

    let movie = seed_item(&db.handle, movie_lib.id, "/movies/film.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        movie.id.clone(),
        "Film",
        Some(2010),
        None,
    )
    .await;
    let track = seed_item(&db.handle, music_lib.id, "/music/song.flac", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        track.id.clone(),
        "Song",
        Some(2011),
        None,
    )
    .await;

    let rules = [SmartPlaylistRule::LibraryType {
        operator: EqualityOperator::Eq,
        value: "movie".to_owned(),
    }];
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id.clone(),
        t,
        SmartPlaylistSort::AddedDesc,
    )
    .await;

    assert_eq!(total, 1);
    assert_eq!(items[0].id, movie.id);
}

#[tokio::test]
async fn title_rule_uses_substring_match() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

    let matrix = seed_item(&db.handle, lib.id.clone(), "/movies/example_title.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        matrix.id.clone(),
        "Example Title",
        Some(1999),
        None,
    )
    .await;
    let other = seed_item(&db.handle, lib.id.clone(), "/movies/other.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        other.id.clone(),
        "Something Else",
        Some(2000),
        None,
    )
    .await;

    let rules = [SmartPlaylistRule::Title {
        value: "atri".to_owned(),
    }];
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id.clone(),
        t,
        SmartPlaylistSort::AddedDesc,
    )
    .await;

    assert_eq!(total, 1);
    assert_eq!(items[0].id, matrix.id);
}

#[tokio::test]
async fn empty_rules_match_everything() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
    let a = seed_item(&db.handle, lib.id.clone(), "/movies/a.mkv", t).await;
    seed_metadata(&db.handle, &pool, a.id.clone(), "A", Some(2000), None).await;
    let b = seed_item(&db.handle, lib.id.clone(), "/movies/b.mkv", t).await;
    seed_metadata(&db.handle, &pool, b.id.clone(), "B", Some(2001), None).await;

    let (items, total) = evaluate(
        &pool,
        &[],
        owner.id.clone(),
        t,
        SmartPlaylistSort::AddedDesc,
    )
    .await;
    assert_eq!(total, 2);
    assert_eq!(items.len(), 2);
}

#[tokio::test]
async fn rating_sort_orders_results() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

    let meh = seed_item(&db.handle, lib.id.clone(), "/movies/meh.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        meh.id.clone(),
        "Meh",
        Some(2000),
        Some(5.0),
    )
    .await;
    let great = seed_item(&db.handle, lib.id.clone(), "/movies/great.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        great.id.clone(),
        "Great",
        Some(2001),
        Some(8.5),
    )
    .await;

    let (items, _) = evaluate(
        &pool,
        &[],
        owner.id.clone(),
        t,
        SmartPlaylistSort::RatingDesc,
    )
    .await;
    assert_eq!(
        items[0].id, great.id,
        "rating_desc puts the higher rating first"
    );
    assert_eq!(items[1].id, meh.id);
}

#[tokio::test]
async fn unknown_rule_field_is_rejected_at_parse() {
    let unknown_field = serde_json::from_value::<Vec<SmartPlaylistRule>>(
        json!([{"field": "nonexistent", "value": 1}]),
    );
    assert!(
        unknown_field.is_err(),
        "unknown rule field must fail deserialization"
    );

    let unknown_operator = serde_json::from_value::<Vec<SmartPlaylistRule>>(
        json!([{"field": "year", "operator": "approx", "value": 2000}]),
    );
    assert!(
        unknown_operator.is_err(),
        "unknown operator must fail deserialization"
    );

    let malformed = serde_json::from_value::<Vec<SmartPlaylistRule>>(json!({"not": "an array"}));
    assert!(malformed.is_err());
}

#[tokio::test]
async fn restriction_filter_excludes_restricted_items_from_evaluation() {
    let db = test_db().await;
    let owner = seed_owner(&db.handle).await;
    let pool = db.pool.clone();
    let t = now_secs();
    let lib = seed_library(&db.handle, "Parental", LibraryType::Movie).await;

    let allowed = seed_item(&db.handle, lib.id.clone(), "/movies/kid.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        allowed.id.clone(),
        "Kid",
        Some(2020),
        Some(7.0),
    )
    .await;
    let restricted = seed_item(&db.handle, lib.id.clone(), "/movies/scary.mkv", t).await;
    seed_metadata(
        &db.handle,
        &pool,
        restricted.id.clone(),
        "Scary",
        Some(2021),
        Some(8.0),
    )
    .await;

    // Give the restricted item an R rating (seed_metadata hardcodes None, so
    // update the stored rating directly).
    test_support::update_media_metadata(
        &db.handle,
        &pool,
        &crate::models::UpdateMediaMetadata {
            media_item_id: restricted.id.clone(),
            title: "Scary".to_owned(),
            year: Some(2021),
            runtime: Some(120),
            overview: Some("Test overview".to_owned()),
            poster_url: None,
            backdrop_url: None,
            provider_id: None,
            provider: None,
            release_date: None,
            vote_average: Some(8.0),
            vote_count: None,
            content_rating: Some("R".to_owned()),
            needs_review: false,
        },
    )
    .await
    .expect("set R rating");

    let restriction = ContentRestriction::from_max_rating("PG-13");
    let params = EvaluateSmartPlaylistParams {
        filter: filter(&[], owner.id, t),
        sort: SmartPlaylistSort::AddedDesc,
        offset: 0,
        limit: 20,
    };

    let items = find_matching_items(&pool, &params, Some(&restriction))
        .await
        .expect("matching items");
    let ids: Vec<ItemId> = items.iter().map(|i| i.id.clone()).collect();
    assert!(ids.contains(&allowed.id));
    assert!(
        !ids.contains(&restricted.id),
        "restricted item must be absent from playlist evaluation: {ids:?}"
    );

    let total = count_matching_items(&pool, &params.filter, Some(&restriction))
        .await
        .expect("count");
    assert_eq!(total, 1);

    // Without a restriction the same evaluation includes the R item.
    let all = find_matching_items(&pool, &params, None)
        .await
        .expect("unrestricted");
    assert_eq!(all.len(), 2);
}
