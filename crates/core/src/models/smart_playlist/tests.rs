//! Repository tests for smart playlists (MAR-026).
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
use crate::models::library::{insert as insert_library, Library, LibraryType, NewLibrary};
use crate::models::media_item::{self, NewMediaItem};
use crate::models::media_metadata::{self, NewMediaMetadata};
use crate::models::playback_state::{self, UpsertPlaybackState};
use crate::models::user::{self, NewUser};
use crate::models::{Genre, MediaItem, ModelError, NewGenre, NewMediaItemGenre, User};
use crate::parental::ContentRestriction;
use crate::test_support::{now_secs, test_pool};
use serde_json::json;
use sqlx::SqlitePool;

const DAY: i64 = 86_400;

// ---------------------------------------------------------------------------
// Seed helpers
// ---------------------------------------------------------------------------

async fn seed_library(pool: &SqlitePool, name: &str, type_: LibraryType) -> Library {
    let t = now_secs();
    insert_library(
        pool,
        &NewLibrary {
            name: name.to_owned(),
            r#type: type_,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("seed library")
}

async fn seed_item(
    pool: &SqlitePool,
    library_id: LibraryId,
    path: &str,
    created_at: i64,
) -> MediaItem {
    media_item::insert(
        pool,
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
    pool: &SqlitePool,
    item_id: ItemId,
    title: &str,
    year: Option<i64>,
    rating: Option<f64>,
) {
    let t = now_secs();
    media_metadata::insert(
        pool,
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

async fn tag_genre(pool: &SqlitePool, item_id: ItemId, name: &str) -> Genre {
    let t = now_secs();
    let genre = match genre::find_by_name(pool, name).await.expect("find genre") {
        Some(existing) => existing,
        None => genre::insert(
            pool,
            &NewGenre {
                name: name.to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed genre"),
    };
    genre::tag_item(
        pool,
        &NewMediaItemGenre {
            media_item_id: item_id,
            genre_id: genre.id,
            created_at: t,
        },
    )
    .await
    .expect("tag item");
    genre
}

async fn seed_owner(pool: &SqlitePool) -> User {
    let t = now_secs();
    user::insert(
        pool,
        &NewUser {
            username: format!("owner-{t}"),
            password_hash: "placeholder".to_owned(),
            display_name: None,
            is_admin: false,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("seed owner")
}

async fn seed_playlist(
    pool: &SqlitePool,
    owner: UserId,
    name: &str,
    rules: serde_json::Value,
    sort_order: Option<&str>,
) -> SmartPlaylist {
    let t = now_secs();
    insert(
        pool,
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

// ---------------------------------------------------------------------------
// Rule/filter helpers
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// CRUD
// ---------------------------------------------------------------------------

#[tokio::test]
async fn insert_and_find_round_trip_preserves_rules_json() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let rules = json!([
        {"field": "watched", "value": false},
        {"field": "year", "operator": "gte", "value": 2000}
    ]);
    let playlist = seed_playlist(
        &pool,
        owner.id,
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
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let t = now_secs();
    let older = insert(
        &pool,
        &NewSmartPlaylist::builder()
            .owner_user_id(owner.id)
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
        &pool,
        &NewSmartPlaylist::builder()
            .owner_user_id(owner.id)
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

    let list = find_by_owner_id(&pool, owner.id).await.expect("list");
    assert_eq!(
        list.iter().map(|p| p.id).collect::<Vec<_>>(),
        vec![newer.id, older.id]
    );
}

#[tokio::test]
async fn update_replaces_name_rules_and_sort() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let playlist = seed_playlist(
        &pool,
        owner.id,
        "Before",
        json!([{"field":"watched","value":false}]),
        None,
    )
    .await;
    let t = now_secs();

    let new_rules = json!([{"field": "library_type", "operator": "eq", "value": "movie"}]);
    let updated = update(
        &pool,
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
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let playlist = seed_playlist(&pool, owner.id, "Doomed", json!([]), None).await;

    delete(&pool, playlist.id).await.expect("delete");
    let missing = find_by_id(&pool, playlist.id).await;
    assert!(matches!(missing, Err(ModelError::SmartPlaylistNotFound(_))));

    let again = delete(&pool, playlist.id).await;
    assert!(matches!(again, Err(ModelError::SmartPlaylistNotFound(_))));
}

#[tokio::test]
async fn builder_rejects_empty_name() {
    let owner = UserId(1);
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

// ---------------------------------------------------------------------------
// Evaluation — the acceptance criteria
// ---------------------------------------------------------------------------

#[tokio::test]
async fn multiple_rules_apply_as_and() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let t = now_secs();
    let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

    let die_hard = seed_item(&pool, lib.id, "/movies/die-hard.mkv", t).await;
    seed_metadata(&pool, die_hard.id, "Die Hard", Some(1988), None).await;
    tag_genre(&pool, die_hard.id, "action").await;

    let gladiator = seed_item(&pool, lib.id, "/movies/gladiator.mkv", t).await;
    seed_metadata(&pool, gladiator.id, "Gladiator", Some(2000), None).await;
    tag_genre(&pool, gladiator.id, "action").await;

    let titanic = seed_item(&pool, lib.id, "/movies/titanic.mkv", t).await;
    seed_metadata(&pool, titanic.id, "Titanic", Some(1997), None).await;
    tag_genre(&pool, titanic.id, "romance").await;

    // genre = action AND year >= 2000 → only Gladiator.
    let rules = [
        genre_in(&["action"]),
        year_rule(ComparisonOperator::Gte, 2000),
    ];
    let (items, total) = evaluate(&pool, &rules, owner.id, t, SmartPlaylistSort::AddedDesc).await;

    assert_eq!(total, 1);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, gladiator.id);
}

#[tokio::test]
async fn empty_result_returns_cleanly_not_an_error() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let t = now_secs();
    let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;
    let item = seed_item(&pool, lib.id, "/movies/one.mkv", t).await;
    seed_metadata(&pool, item.id, "One", Some(1990), None).await;

    let rules = [year_rule(ComparisonOperator::Gte, 3000)];
    let (items, total) = evaluate(&pool, &rules, owner.id, t, SmartPlaylistSort::AddedDesc).await;

    assert_eq!(total, 0);
    assert!(items.is_empty(), "no-match evaluation must not error");
}

#[tokio::test]
async fn watched_state_reflects_update_on_the_very_next_read() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let t = now_secs();
    let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

    let a = seed_item(&pool, lib.id, "/movies/a.mkv", t).await;
    seed_metadata(&pool, a.id, "Movie A", Some(2000), None).await;
    let b = seed_item(&pool, lib.id, "/movies/b.mkv", t).await;
    seed_metadata(&pool, b.id, "Movie B", Some(2001), None).await;

    let unwatched = [SmartPlaylistRule::Watched { value: false }];
    let (_items, total) =
        evaluate(&pool, &unwatched, owner.id, t, SmartPlaylistSort::AddedDesc).await;
    assert_eq!(total, 2, "both movies start unwatched");

    // MAR-025 update: finish Movie A (position >= 95% flips completed).
    playback_state::upsert(
        &pool,
        &UpsertPlaybackState {
            user_id: owner.id,
            media_item_id: a.id,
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
        owner.id,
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
        owner.id,
        t + 1,
        SmartPlaylistSort::AddedDesc,
    )
    .await;
    assert_eq!(total, 1);
    assert_eq!(items[0].id, a.id);
}

#[tokio::test]
async fn genre_multi_value_returns_each_item_once() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let t = now_secs();
    let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;
    let item = seed_item(&pool, lib.id, "/movies/both.mkv", t).await;
    seed_metadata(&pool, item.id, "Both", Some(2010), None).await;
    tag_genre(&pool, item.id, "action").await;
    tag_genre(&pool, item.id, "comedy").await;

    // "Action OR Comedy" via an array value on one field.
    let rules = [genre_in(&["action", "comedy"])];
    let (items, total) = evaluate(&pool, &rules, owner.id, t, SmartPlaylistSort::AddedDesc).await;

    assert_eq!(
        total, 1,
        "an item tagged with two matching genres appears once"
    );
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, item.id);
}

#[tokio::test]
async fn genre_not_in_excludes_matching_items() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let t = now_secs();
    let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

    let action = seed_item(&pool, lib.id, "/movies/action.mkv", t).await;
    seed_metadata(&pool, action.id, "Action Flick", Some(2005), None).await;
    tag_genre(&pool, action.id, "action").await;
    let comedy = seed_item(&pool, lib.id, "/movies/comedy.mkv", t).await;
    seed_metadata(&pool, comedy.id, "Comedy Flick", Some(2006), None).await;
    tag_genre(&pool, comedy.id, "comedy").await;

    let rules = [genre_not_in(&["comedy"])];
    let (items, total) = evaluate(&pool, &rules, owner.id, t, SmartPlaylistSort::AddedDesc).await;

    assert_eq!(total, 1);
    assert_eq!(items[0].id, action.id);
}

#[tokio::test]
async fn added_within_days_is_a_sliding_window() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let now = now_secs();
    let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

    let fresh = seed_item(&pool, lib.id, "/movies/fresh.mkv", now - 29 * DAY).await;
    seed_metadata(&pool, fresh.id, "Fresh", Some(2024), None).await;
    let stale = seed_item(&pool, lib.id, "/movies/stale.mkv", now - 31 * DAY).await;
    seed_metadata(&pool, stale.id, "Stale", Some(2023), None).await;

    let rules = [SmartPlaylistRule::AddedWithinDays { value: 30 }];
    let (items, total) = evaluate(&pool, &rules, owner.id, now, SmartPlaylistSort::AddedDesc).await;
    assert_eq!(
        total, 1,
        "only the item added within the last 30 days matches"
    );
    assert_eq!(items[0].id, fresh.id);

    // Two days later the window has slid — the same playlist now matches nothing.
    let (items, total) = evaluate(
        &pool,
        &rules,
        owner.id,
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
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let t = now_secs();
    let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

    let no_year = seed_item(&pool, lib.id, "/movies/noyear.mkv", t).await;
    seed_metadata(&pool, no_year.id, "No Year", None, None).await;
    let with_year = seed_item(&pool, lib.id, "/movies/withyear.mkv", t).await;
    seed_metadata(&pool, with_year.id, "With Year", Some(2010), None).await;

    let rules = [year_rule(ComparisonOperator::Gte, 2000)];
    let (items, total) = evaluate(&pool, &rules, owner.id, t, SmartPlaylistSort::AddedDesc).await;

    assert_eq!(total, 1, "NULL year never matches a comparison rule");
    assert_eq!(items[0].id, with_year.id);
}

#[tokio::test]
async fn library_type_rule_filters_by_library() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let t = now_secs();
    let movie_lib = seed_library(&pool, "Movies", LibraryType::Movie).await;
    let music_lib = seed_library(&pool, "Music", LibraryType::Music).await;

    let movie = seed_item(&pool, movie_lib.id, "/movies/film.mkv", t).await;
    seed_metadata(&pool, movie.id, "Film", Some(2010), None).await;
    let track = seed_item(&pool, music_lib.id, "/music/song.flac", t).await;
    seed_metadata(&pool, track.id, "Song", Some(2011), None).await;

    let rules = [SmartPlaylistRule::LibraryType {
        operator: EqualityOperator::Eq,
        value: "movie".to_owned(),
    }];
    let (items, total) = evaluate(&pool, &rules, owner.id, t, SmartPlaylistSort::AddedDesc).await;

    assert_eq!(total, 1);
    assert_eq!(items[0].id, movie.id);
}

#[tokio::test]
async fn title_rule_uses_substring_match() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let t = now_secs();
    let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

    let matrix = seed_item(&pool, lib.id, "/movies/example_title.mkv", t).await;
    seed_metadata(&pool, matrix.id, "Example Title", Some(1999), None).await;
    let other = seed_item(&pool, lib.id, "/movies/other.mkv", t).await;
    seed_metadata(&pool, other.id, "Something Else", Some(2000), None).await;

    let rules = [SmartPlaylistRule::Title {
        value: "atri".to_owned(),
    }];
    let (items, total) = evaluate(&pool, &rules, owner.id, t, SmartPlaylistSort::AddedDesc).await;

    assert_eq!(total, 1);
    assert_eq!(items[0].id, matrix.id);
}

#[tokio::test]
async fn empty_rules_match_everything() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let t = now_secs();
    let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;
    let a = seed_item(&pool, lib.id, "/movies/a.mkv", t).await;
    seed_metadata(&pool, a.id, "A", Some(2000), None).await;
    let b = seed_item(&pool, lib.id, "/movies/b.mkv", t).await;
    seed_metadata(&pool, b.id, "B", Some(2001), None).await;

    let (items, total) = evaluate(&pool, &[], owner.id, t, SmartPlaylistSort::AddedDesc).await;
    assert_eq!(total, 2);
    assert_eq!(items.len(), 2);
}

#[tokio::test]
async fn rating_sort_orders_results() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let t = now_secs();
    let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

    let meh = seed_item(&pool, lib.id, "/movies/meh.mkv", t).await;
    seed_metadata(&pool, meh.id, "Meh", Some(2000), Some(5.0)).await;
    let great = seed_item(&pool, lib.id, "/movies/great.mkv", t).await;
    seed_metadata(&pool, great.id, "Great", Some(2001), Some(8.5)).await;

    let (items, _) = evaluate(&pool, &[], owner.id, t, SmartPlaylistSort::RatingDesc).await;
    assert_eq!(
        items[0].id, great.id,
        "rating_desc puts the higher rating first"
    );
    assert_eq!(items[1].id, meh.id);
}

// ---------------------------------------------------------------------------
// Rule validation — create-time rejection
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Parental-controls filter (MAR-034)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn restriction_filter_excludes_restricted_items_from_evaluation() {
    let pool = test_pool().await;
    let owner = seed_owner(&pool).await;
    let t = now_secs();
    let lib = seed_library(&pool, "Parental", LibraryType::Movie).await;

    let allowed = seed_item(&pool, lib.id, "/movies/kid.mkv", t).await;
    seed_metadata(&pool, allowed.id, "Kid", Some(2020), Some(7.0)).await;
    let restricted = seed_item(&pool, lib.id, "/movies/scary.mkv", t).await;
    seed_metadata(&pool, restricted.id, "Scary", Some(2021), Some(8.0)).await;

    // Give the restricted item an R rating (seed_metadata hardcodes None, so
    // update the stored rating directly).
    media_metadata::update(
        &pool,
        &crate::models::UpdateMediaMetadata {
            media_item_id: restricted.id,
            title: "Scary".to_owned(),
            year: Some(2021),
            runtime: Some(120),
            overview: Some("Test overview".to_owned()),
            poster_url: None,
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
    let ids: Vec<ItemId> = items.iter().map(|i| i.id).collect();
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
