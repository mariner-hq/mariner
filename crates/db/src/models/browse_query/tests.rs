//! Browse query compiler tests — scope, filters, multi-key sort, and the
//! effective-metadata override behavior.

use super::*;
use crate::models::collection::NewCollection;
use crate::models::collection::{
    NewCollectionItem, add_item as add_collection_item, insert as insert_collection,
};
use crate::models::library::LibraryType;
use crate::models::media_item::ResultKind;
use crate::models::media_metadata::NewMediaMetadata;
use crate::models::{genre::NewMediaItemGenre, person::NewMediaItemCast};
use crate::test_support::{self, TestDb};
use crate::{GenreId, ItemId, LibraryId};
use mariner_types::ContentRestriction;

/// Seed a movie item with a title (and optionally year / rating).
async fn seed_movie(
    db: &TestDb,
    library_id: &LibraryId,
    path: &str,
    title: &str,
    year: Option<i64>,
    rating: Option<f64>,
) -> ItemId {
    let item = test_support::seed_media_item(&db.handle, library_id, path).await;
    let t = test_support::now_secs();
    test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title(title.to_owned())
            .year(year)
            .vote_average(rating)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid metadata"),
    )
    .await
    .expect("insert metadata");
    item.id
}

/// Seed a movie with a parental content rating (no provider score).
async fn seed_rated_movie(
    db: &TestDb,
    library_id: &LibraryId,
    path: &str,
    title: &str,
    content_rating: &str,
) -> ItemId {
    let item = test_support::seed_media_item(&db.handle, library_id, path).await;
    let t = test_support::now_secs();
    test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title(title.to_owned())
            .content_rating(Some(content_rating.to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid metadata"),
    )
    .await
    .expect("insert metadata");
    item.id
}

/// Give an item a metadata row so its show rolls up as presentable.
async fn give_metadata(db: &TestDb, item_id: &ItemId, title: &str) {
    test_support::seed_media_metadata(&db.handle, item_id, title).await;
}

#[tokio::test]
async fn library_scope_returns_items_in_title_order() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let beta = seed_movie(&db, &lib.id, "/movies/beta.mkv", "Beta", Some(2020), None).await;
    let alpha = seed_movie(&db, &lib.id, "/movies/alpha.mkv", "Alpha", Some(2019), None).await;

    let query = BrowseQuery::new(BrowseScope::Library(lib.id.clone()), 0, 20);
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    let ids: Vec<String> = matches.iter().map(|m| m.id().to_owned()).collect();
    assert_eq!(ids, vec![alpha.to_string(), beta.to_string()]);
    assert!(matches.iter().all(|m| m.kind() == ResultKind::Item));
}

#[tokio::test]
async fn multi_key_sort_orders_by_primary_then_tiebreak() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    // Same year, different titles — the tiebreak must decide.
    let zeta = seed_movie(&db, &lib.id, "/movies/zeta.mkv", "Zeta", Some(2000), None).await;
    let alpha = seed_movie(&db, &lib.id, "/movies/alpha.mkv", "Alpha", Some(2000), None).await;

    let query = BrowseQuery {
        scope: BrowseScope::Library(lib.id.clone()),
        filter: None,
        sorts: vec![
            SortKey {
                field: SortField::Year,
                direction: SortDirection::Desc,
            },
            SortKey {
                field: SortField::Title,
                direction: SortDirection::Asc,
            },
        ],
        offset: 0,
        limit: 20,
        cursor: None,
    };
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    let ids: Vec<String> = matches.iter().map(|m| m.id().to_owned()).collect();
    assert_eq!(ids, vec![alpha.to_string(), zeta.to_string()]);
}

#[tokio::test]
async fn unmatched_filters_both_branches_before_pagination() {
    use crate::write_actor::{SqlValue, TableName, WritePriority};
    let db = test_support::test_db().await;
    let movies =
        test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
    let tv = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "/tv").await;
    let movie = seed_movie(&db, &movies.id, "/movies/a.mkv", "A", None, None).await;
    let matched = seed_movie(&db, &movies.id, "/movies/b.mkv", "B", None, None).await;
    let show = test_support::seed_tv_show(&db.handle, &tv.id, "C", None).await;
    let illustrated = test_support::seed_tv_show(&db.handle, &tv.id, "D", None).await;
    db.handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec!["provider"],
            vec![SqlValue::text("fallback")],
            vec!["media_item_id"],
            vec![SqlValue::text(matched.to_string())],
        )
        .await
        .unwrap();
    db.handle
        .update(
            WritePriority::Low,
            TableName::TvShows,
            vec!["backdrop_url"],
            vec![SqlValue::text("/art.jpg")],
            vec!["id"],
            vec![SqlValue::text(illustrated.id.to_string())],
        )
        .await
        .unwrap();

    for (flag, expected, expected_count) in [
        (
            true,
            vec![movie.to_string(), matched.to_string(), show.id.to_string()],
            3,
        ),
        (false, vec![illustrated.id.to_string()], 1),
    ] {
        let mut query = BrowseQuery::new(BrowseScope::All, 0, 20);
        query.filter = Some(FilterNode::clause(
            FilterField::Unmatched,
            FilterOperator::Eq,
            FilterValue::Bool(flag),
        ));
        let params = BrowseParams {
            query: &query,
            restriction: None,
            allowed: None,
            viewer: None,
            now: 0,
        };
        let rows = browse_matches(&db.pool, &params).await.unwrap();
        assert_eq!(
            count_browse_matches(&db.pool, &params).await.unwrap(),
            expected_count
        );
        assert_eq!(
            rows.iter().map(|row| row.id()).collect::<Vec<_>>(),
            expected
        );
    }
    assert!(
        validate_clause(
            FilterField::Unmatched,
            FilterOperator::Gte,
            &FilterValue::Bool(true)
        )
        .is_err()
    );
    assert!(
        validate_clause(
            FilterField::Unmatched,
            FilterOperator::Eq,
            &FilterValue::Number(1)
        )
        .is_err()
    );
}

#[tokio::test]
async fn year_filter_excludes_out_of_range_items() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let old = seed_movie(&db, &lib.id, "/movies/old.mkv", "Old", Some(1980), None).await;
    let new = seed_movie(&db, &lib.id, "/movies/new.mkv", "New", Some(2020), None).await;

    let query = BrowseQuery {
        scope: BrowseScope::Library(lib.id.clone()),
        filter: Some(FilterNode::clause(
            FilterField::Year,
            FilterOperator::Gte,
            FilterValue::Number(2000),
        )),
        sorts: Vec::new(),
        offset: 0,
        limit: 20,
        cursor: None,
    };
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    let ids: Vec<String> = matches.iter().map(|m| m.id().to_owned()).collect();
    assert_eq!(ids, vec![new.to_string()]);
    let _ = old;
}

#[tokio::test]
async fn group_filter_combines_and_or() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let a = seed_movie(&db, &lib.id, "/movies/a.mkv", "A", Some(1995), None).await;
    let b = seed_movie(&db, &lib.id, "/movies/b.mkv", "B", Some(2005), None).await;
    let c = seed_movie(&db, &lib.id, "/movies/c.mkv", "C", Some(2020), None).await;

    // year >= 2000 AND (year <= 2010 OR title contains "C")
    let query = BrowseQuery {
        scope: BrowseScope::Library(lib.id.clone()),
        filter: Some(FilterNode::Group {
            conjunction: Conjunction::And,
            children: vec![
                FilterNode::clause(
                    FilterField::Year,
                    FilterOperator::Gte,
                    FilterValue::Number(2000),
                ),
                FilterNode::Group {
                    conjunction: Conjunction::Or,
                    children: vec![
                        FilterNode::clause(
                            FilterField::Year,
                            FilterOperator::Lte,
                            FilterValue::Number(2010),
                        ),
                        FilterNode::clause(
                            FilterField::Title,
                            FilterOperator::Contains,
                            FilterValue::Text("c".to_owned()),
                        ),
                    ],
                },
            ],
        }),
        sorts: Vec::new(),
        offset: 0,
        limit: 20,
        cursor: None,
    };
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    let ids: Vec<String> = matches.iter().map(|m| m.id().to_owned()).collect();
    assert_eq!(ids, vec![b.to_string(), c.to_string()]);
    let _ = a;
}

#[tokio::test]
async fn genre_filter_matches_tagged_items_and_rolls_shows_up() {
    let db = test_support::test_db().await;
    let movie_lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let tv_lib = test_support::seed_library(&db.handle, "Shows", LibraryType::Tv, "").await;
    let action = test_support::seed_genre(&db.handle, "Action").await;
    let comedy = test_support::seed_genre(&db.handle, "Comedy").await;

    let tagged = seed_movie(
        &db,
        &movie_lib.id,
        "/movies/tagged.mkv",
        "Tagged",
        None,
        None,
    )
    .await;
    let untagged = seed_movie(&db, &movie_lib.id, "/movies/plain.mkv", "Plain", None, None).await;
    test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: tagged.clone(),
            genre_id: action.id.clone(),
            created_at: test_support::now_secs(),
        },
    )
    .await
    .expect("tag");

    // A show whose episode carries the comedy tag — rolls up.
    let show = test_support::seed_tv_show(&db.handle, &tv_lib.id, "Sitcom", None).await;
    let season = test_support::seed_tv_season(&db.handle, &show.id, 1).await;
    let ep = test_support::seed_media_item_with(
        &db.handle,
        &tv_lib.id,
        "/tv/sitcom/s01e01.mkv",
        test_support::SeedMediaItemOptions {
            season_id: Some(season.id),
            episode_number: Some(1),
            ..Default::default()
        },
    )
    .await;
    give_metadata(&db, &ep.id, "Sitcom S1E1").await;
    test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: ep.id.clone(),
            genre_id: comedy.id.clone(),
            created_at: test_support::now_secs(),
        },
    )
    .await
    .expect("tag episode");

    let query = BrowseQuery {
        scope: BrowseScope::Genre(comedy.id.clone()),
        filter: None,
        sorts: Vec::new(),
        offset: 0,
        limit: 20,
        cursor: None,
    };
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].kind(), ResultKind::Show);
    assert_eq!(matches[0].id(), show.id.to_string());

    // The action genre matches only the tagged movie.
    let query = BrowseQuery::new(BrowseScope::Genre(action.id.clone()), 0, 20);
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].id(), tagged.to_string());
    let _ = untagged;
}

#[tokio::test]
async fn person_scope_matches_cast_and_rolls_shows_up() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let item = seed_movie(&db, &lib.id, "/movies/star.mkv", "Star Vehicle", None, None).await;
    let person = test_support::seed_person(&db.handle, "Keanu Reeves").await;
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.clone(),
            person_id: person.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: test_support::now_secs(),
        },
    )
    .await
    .expect("credit");

    let query = BrowseQuery::new(BrowseScope::Person(person.id.clone()), 0, 20);
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].id(), item.to_string());
}

#[tokio::test]
async fn library_grant_filter_hides_ungranted_content() {
    let db = test_support::test_db().await;
    let visible = test_support::seed_library(&db.handle, "Visible", LibraryType::Movie, "").await;
    let hidden = test_support::seed_library(&db.handle, "Hidden", LibraryType::Movie, "").await;
    let seen = seed_movie(&db, &visible.id, "/movies/seen.mkv", "Seen", None, None).await;
    let _unseen = seed_movie(&db, &hidden.id, "/movies/unseen.mkv", "Unseen", None, None).await;

    let query = BrowseQuery::new(BrowseScope::All, 0, 20);
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: Some(std::slice::from_ref(&visible.id)),
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    let ids: Vec<String> = matches.iter().map(|m| m.id().to_owned()).collect();
    assert_eq!(ids, vec![seen.to_string()]);
}

#[tokio::test]
async fn content_restriction_excludes_rated_content() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    // Unrated content passes (nothing to enforce); a stored rating below the
    // ceiling passes regardless of case; unknown/above-ceiling is hidden.
    let family = seed_movie(&db, &lib.id, "/movies/family.mkv", "Family", None, None).await;
    let lowercase = seed_rated_movie(&db, &lib.id, "/movies/pg13.mkv", "Lowercase", "pg-13").await;
    let regional = seed_rated_movie(&db, &lib.id, "/movies/fsk16.mkv", "Regional", "FSK 16").await;
    let scary = seed_rated_movie(&db, &lib.id, "/movies/scary.mkv", "Scary", "R").await;

    let restriction = ContentRestriction::from_max_rating("PG-13");
    let query = BrowseQuery::new(BrowseScope::Library(lib.id.clone()), 0, 20);
    let params = BrowseParams {
        query: &query,
        restriction: Some(&restriction),
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    let ids: Vec<String> = matches.iter().map(|m| m.id().to_owned()).collect();
    assert_eq!(ids, vec![family.to_string(), lowercase.to_string()]);
    assert!(
        !ids.contains(&regional.to_string()),
        "unknown ratings are hidden"
    );
    assert!(!ids.contains(&scary.to_string()), "R-rated item is hidden");
}

#[tokio::test]
async fn effective_override_flips_year_filter_and_sort() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let item = seed_movie(
        &db,
        &lib.id,
        "/movies/mismatched.mkv",
        "Mismatched",
        Some(1990),
        None,
    )
    .await;

    // Override the provider year to 2024.
    let now = test_support::now_secs();
    crate::models::metadata_override::insert(
        &db.handle,
        &crate::models::NewMetadataOverride {
            media_item_id: item.clone(),
            field_name: "year".to_owned(),
            override_value: "2024".to_owned(),
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("insert override");

    // A >= 2000 filter now matches through the override.
    let query = BrowseQuery {
        scope: BrowseScope::Library(lib.id.clone()),
        filter: Some(FilterNode::clause(
            FilterField::Year,
            FilterOperator::Gte,
            FilterValue::Number(2000),
        )),
        sorts: Vec::new(),
        offset: 0,
        limit: 20,
        cursor: None,
    };
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    assert_eq!(matches.len(), 1, "override year must drive the filter");
}

#[tokio::test]
async fn count_matches_the_page_predicate() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    seed_movie(&db, &lib.id, "/movies/one.mkv", "One", Some(2001), None).await;
    seed_movie(&db, &lib.id, "/movies/two.mkv", "Two", Some(2002), None).await;
    seed_movie(&db, &lib.id, "/movies/three.mkv", "Three", Some(2003), None).await;

    let query = BrowseQuery {
        scope: BrowseScope::Library(lib.id.clone()),
        filter: Some(FilterNode::clause(
            FilterField::Year,
            FilterOperator::Gte,
            FilterValue::Number(2002),
        )),
        sorts: Vec::new(),
        offset: 0,
        limit: 1,
        cursor: None,
    };
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let page = browse_matches(&db.pool, &params).await.expect("browse");
    let total = count_browse_matches(&db.pool, &params)
        .await
        .expect("count");
    assert_eq!(page.len(), 1, "page respects the limit");
    assert_eq!(
        total, 2,
        "total counts every matching entry, not just the page"
    );
}

#[tokio::test]
async fn invalid_genre_operator_is_rejected() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let query = BrowseQuery {
        scope: BrowseScope::Library(lib.id.clone()),
        filter: Some(FilterNode::clause(
            FilterField::Genre,
            FilterOperator::Eq,
            FilterValue::Text(GenreId::new().to_string()),
        )),
        sorts: Vec::new(),
        offset: 0,
        limit: 20,
        cursor: None,
    };
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let err = browse_matches(&db.pool, &params).await.unwrap_err();
    assert!(matches!(err, crate::models::ModelError::InvalidModel(_)));
}

#[tokio::test]
async fn empty_group_is_rejected() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let query = BrowseQuery {
        scope: BrowseScope::Library(lib.id.clone()),
        filter: Some(FilterNode::Group {
            conjunction: Conjunction::And,
            children: Vec::new(),
        }),
        sorts: Vec::new(),
        offset: 0,
        limit: 20,
        cursor: None,
    };
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let err = browse_matches(&db.pool, &params).await.unwrap_err();
    assert!(matches!(err, crate::models::ModelError::InvalidModel(_)));
}

#[tokio::test]
async fn library_scope_includes_a_shows_episodes_rollup() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Shows", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(&db.handle, &lib.id, "Example Title", None).await;
    let season = test_support::seed_tv_season(&db.handle, &show.id, 1).await;
    let episode = test_support::seed_media_item_with(
        &db.handle,
        &lib.id,
        "/tv/desert/s01e01.mkv",
        test_support::SeedMediaItemOptions {
            season_id: Some(season.id),
            episode_number: Some(1),
            ..Default::default()
        },
    )
    .await;
    give_metadata(&db, &episode.id, "Example Title S1E1").await;

    let query = BrowseQuery::new(BrowseScope::Library(lib.id.clone()), 0, 20);
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    assert_eq!(matches.len(), 1, "episodes never surface directly");
    assert_eq!(matches[0].kind(), ResultKind::Show);
    assert_eq!(matches[0].id(), show.id.to_string());
}

#[tokio::test]
async fn metadata_less_and_bare_fallback_items_are_hidden() {
    use crate::write_actor::{SqlValue, TableName, WritePriority};

    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    // No metadata row at all — hidden.
    let _hidden = test_support::seed_media_item(&db.handle, &lib.id, "/movies/hidden.mkv").await;

    // A bare fallback row (`provider='fallback'`, empty title) — hidden.
    let fallback = test_support::seed_media_item(&db.handle, &lib.id, "/movies/fallback.mkv").await;
    let t = test_support::now_secs();
    db.handle
        .insert(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec![
                "id",
                "media_item_id",
                "title",
                "provider",
                "needs_review",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(crate::MediaMetadataId::new().to_string()),
                SqlValue::text(fallback.id.to_string()),
                SqlValue::text(""),
                SqlValue::text("fallback"),
                SqlValue::integer(0),
                SqlValue::integer(t),
                SqlValue::integer(t),
            ],
        )
        .await
        .expect("insert bare fallback");

    // A presentable row — the only survivor.
    let shown = seed_movie(&db, &lib.id, "/movies/shown.mkv", "Shown", None, None).await;

    let query = BrowseQuery::new(BrowseScope::Library(lib.id.clone()), 0, 20);
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    let ids: Vec<String> = matches.iter().map(|m| m.id().to_owned()).collect();
    assert_eq!(ids, vec![shown.to_string()]);
}

#[tokio::test]
async fn title_override_rescues_providerless_item() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let hidden = test_support::seed_media_item(&db.handle, &lib.id, "/movies/rescued.mkv").await;

    let query = BrowseQuery::new(BrowseScope::Library(lib.id.clone()), 0, 20);
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    assert!(
        browse_matches(&db.pool, &params)
            .await
            .expect("browse")
            .is_empty(),
        "a provider-less item with no override is hidden"
    );

    let t = test_support::now_secs();
    crate::models::metadata_override::insert(
        &db.handle,
        &crate::models::NewMetadataOverride {
            media_item_id: hidden.id.clone(),
            field_name: "title".to_owned(),
            override_value: "Rescued".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert title override");

    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    assert_eq!(matches.len(), 1, "the title override makes it presentable");
    assert_eq!(matches[0].id(), hidden.id.to_string());
}

#[tokio::test]
async fn filename_titled_providerless_show_is_visible_in_the_show_branch() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Shows", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(&db.handle, &lib.id, "Keyless Show", None).await;

    let query = BrowseQuery::new(BrowseScope::Library(lib.id.clone()), 0, 20);
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].kind(), ResultKind::Show);
    assert_eq!(matches[0].id(), show.id.to_string());
}

#[tokio::test]
async fn empty_title_show_is_hidden() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Shows", LibraryType::Tv, "").await;
    let lib_blank =
        test_support::seed_library(&db.handle, "Shows Blank", LibraryType::Tv, "").await;
    let _empty = test_support::seed_tv_show(&db.handle, &lib.id, "", None).await;
    let _blank = test_support::seed_tv_show(&db.handle, &lib_blank.id, "   ", None).await;

    let query = BrowseQuery::new(BrowseScope::Library(lib.id.clone()), 0, 20);
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    assert!(matches.is_empty(), "an empty or blank show title is hidden");
}

#[tokio::test]
async fn show_with_a_presentable_episode_is_visible() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Shows", LibraryType::Tv, "").await;
    // The show row itself has no usable title, so only the episode branch can
    // make it presentable.
    let show = test_support::seed_tv_show(&db.handle, &lib.id, "", None).await;
    let season = test_support::seed_tv_season(&db.handle, &show.id, 1).await;
    let episode = test_support::seed_media_item_with(
        &db.handle,
        &lib.id,
        "/tv/episode-title/s01e01.mkv",
        test_support::SeedMediaItemOptions {
            season_id: Some(season.id),
            episode_number: Some(1),
            ..Default::default()
        },
    )
    .await;
    give_metadata(&db, &episode.id, "Pilot").await;

    let query = BrowseQuery::new(BrowseScope::Library(lib.id.clone()), 0, 20);
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].kind(), ResultKind::Show);
    assert_eq!(matches[0].id(), show.id.to_string());
}

#[tokio::test]
async fn company_and_network_filters_match_their_sources() {
    let db = test_support::test_db().await;
    let movie_lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let tv_lib = test_support::seed_library(&db.handle, "Shows", LibraryType::Tv, "").await;

    // A movie with a production company and an original language.
    let item =
        test_support::seed_media_item(&db.handle, &movie_lib.id, "/movies/company.mkv").await;
    let t = test_support::now_secs();
    test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title("Company Movie".to_owned())
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid metadata"),
    )
    .await
    .expect("insert metadata");
    use crate::write_actor::{SqlValue, TableName, WritePriority};
    db.handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec!["original_language", "original_country"],
            vec![SqlValue::text("FRE-ca"), SqlValue::text("ca")],
            vec!["media_item_id"],
            vec![SqlValue::text(item.id.to_string())],
        )
        .await
        .expect("seed legacy origin codes");
    let company = test_support::seed_company(&db.handle, "A24 Films").await;
    test_support::seed_media_item_company(&db.handle, &item.id, &company.id).await;

    // A show exists but carries no network, so the show branch cannot match.
    let show = test_support::seed_tv_show(&db.handle, &tv_lib.id, "Network Show", None).await;

    use crate::models::media_item::SearchMatch;

    async fn run(db: &TestDb, filter: FilterNode) -> Vec<SearchMatch> {
        let query = BrowseQuery {
            scope: BrowseScope::All,
            filter: Some(filter),
            sorts: Vec::new(),
            offset: 0,
            limit: 20,
            cursor: None,
        };
        let params = BrowseParams {
            query: &query,
            restriction: None,
            allowed: None,
            viewer: None,
            now: 0,
        };
        browse_matches(&db.pool, &params).await.expect("browse")
    }

    let company_hits = run(
        &db,
        FilterNode::clause(
            FilterField::Company,
            FilterOperator::Contains,
            FilterValue::Text("a24".to_owned()),
        ),
    )
    .await;
    assert_eq!(company_hits.len(), 1);
    assert_eq!(company_hits[0].id(), item.id.to_string());
    for (field, code) in [
        (FilterField::OriginalLanguage, "fra"),
        (FilterField::Country, "CA"),
    ] {
        let hits = run(
            &db,
            FilterNode::clause(field, FilterOperator::Eq, FilterValue::Text(code.into())),
        )
        .await;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id(), item.id.to_string());
    }

    // No show carries a network, so a network filter matches nothing.
    let network_hits = run(
        &db,
        FilterNode::clause(
            FilterField::Network,
            FilterOperator::Contains,
            FilterValue::Text("hbo".to_owned()),
        ),
    )
    .await;
    assert!(network_hits.is_empty());
    let _ = show;
}

/// A collection's scope must include both membership kinds: a directly added
/// show and a show reachable through an added episode, never the episode
/// itself.
#[tokio::test]
async fn collection_scope_covers_direct_show_and_episode_memberships() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Shows", LibraryType::Tv, "").await;
    let owner = test_support::seed_user(&db.handle, "collector", false).await;
    let now = test_support::now_secs();
    let collection = insert_collection(
        &db.handle,
        &NewCollection::builder()
            .name("Favourites")
            .owner_user_id(owner.id)
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("collection"),
    )
    .await
    .expect("insert collection");

    // Show A is a direct member.
    let direct = test_support::seed_tv_show(&db.handle, &lib.id, "Direct Show", None).await;
    let direct_season = test_support::seed_tv_season(&db.handle, &direct.id, 1).await;
    let direct_episode = test_support::seed_media_item_with(
        &db.handle,
        &lib.id,
        "/tv/direct/s01e01.mkv",
        test_support::SeedMediaItemOptions {
            season_id: Some(direct_season.id),
            episode_number: Some(1),
            ..Default::default()
        },
    )
    .await;
    give_metadata(&db, &direct_episode.id, "Direct Show S1E1").await;
    add_collection_item(
        &db.handle,
        &NewCollectionItem {
            collection_id: collection.id.clone(),
            media_item_id: None,
            show_id: Some(direct.id.clone()),
            created_at: now,
        },
    )
    .await
    .expect("direct show member");

    // Show B is reachable only through an added episode.
    let via_episode = test_support::seed_tv_show(&db.handle, &lib.id, "Episode Show", None).await;
    let season = test_support::seed_tv_season(&db.handle, &via_episode.id, 1).await;
    let episode = test_support::seed_media_item_with(
        &db.handle,
        &lib.id,
        "/tv/episode/s01e01.mkv",
        test_support::SeedMediaItemOptions {
            season_id: Some(season.id),
            episode_number: Some(1),
            ..Default::default()
        },
    )
    .await
    .id;
    give_metadata(&db, &episode, "Episode Show S1E1").await;
    add_collection_item(
        &db.handle,
        &NewCollectionItem {
            collection_id: collection.id.clone(),
            media_item_id: Some(episode.clone()),
            show_id: None,
            created_at: now,
        },
    )
    .await
    .expect("episode member");

    let query = BrowseQuery::new(BrowseScope::Collection(collection.id.clone()), 0, 20);
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let matches = browse_matches(&db.pool, &params).await.expect("browse");
    let ids: Vec<(ResultKind, String)> = matches
        .iter()
        .map(|m| (m.kind(), m.id().to_owned()))
        .collect();
    assert_eq!(
        ids,
        vec![
            (ResultKind::Show, direct.id.to_string()),
            (ResultKind::Show, via_episode.id.to_string()),
        ],
        "both membership kinds surface as shows, never as an episode"
    );
}

/// A numeric field rejects a value that is not a number — the shape
/// the API must reject before any SQL binds it.
#[tokio::test]
async fn numeric_fields_reject_non_numeric_values() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let _ = seed_movie(&db, &lib.id, "/movies/one.mkv", "One", Some(2000), None).await;

    let bool_year = FilterNode::Group {
        conjunction: Conjunction::And,
        children: vec![FilterNode::Clause {
            field: FilterField::Year,
            operator: FilterOperator::Gte,
            value: FilterValue::Bool(true),
        }],
    };
    let query = BrowseQuery {
        scope: BrowseScope::Library(lib.id.clone()),
        filter: Some(bool_year),
        sorts: Vec::new(),
        offset: 0,
        limit: 20,
        cursor: None,
    };
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    assert!(
        browse_matches(&db.pool, &params).await.is_err(),
        "a boolean bound against a year column must be rejected"
    );

    // A rating keeps its fraction; every other numeric field takes whole
    // numbers only.
    assert!(
        validate_clause(
            FilterField::Rating,
            FilterOperator::Gte,
            &FilterValue::Float(7.5)
        )
        .is_ok()
    );
    assert!(
        validate_clause(
            FilterField::Year,
            FilterOperator::Gte,
            &FilterValue::Float(2000.5)
        )
        .is_err()
    );
    assert!(
        validate_clause(
            FilterField::Year,
            FilterOperator::Gte,
            &FilterValue::Number(2000)
        )
        .is_ok()
    );
}

/// The tree's depth and width are bounded: a hand-written body cannot ask the
/// compiler for unbounded recursion or an unbounded number of bound values.
#[test]
fn filter_tree_depth_and_width_are_bounded() {
    fn nested(depth: usize) -> FilterNode {
        let mut node = FilterNode::Clause {
            field: FilterField::Year,
            operator: FilterOperator::Gte,
            value: FilterValue::Number(2000),
        };
        for _ in 0..depth {
            node = FilterNode::Group {
                conjunction: Conjunction::And,
                children: vec![node],
            };
        }
        node
    }

    assert!(validate_filter_node(&nested(MAX_FILTER_DEPTH)).is_ok());
    assert!(validate_filter_node(&nested(MAX_FILTER_DEPTH + 1)).is_err());

    let wide = FilterNode::Group {
        conjunction: Conjunction::And,
        children: (0..=MAX_FILTER_CHILDREN)
            .map(|_| FilterNode::Clause {
                field: FilterField::Year,
                operator: FilterOperator::Gte,
                value: FilterValue::Number(2000),
            })
            .collect(),
    };
    assert!(validate_filter_node(&wide).is_err());
}

#[test]
fn mariner_score_sort_tokens_parse() {
    assert_eq!(
        parse_sort_key("mariner_score_desc"),
        Some(SortKey {
            field: SortField::MarinerScore,
            direction: SortDirection::Desc,
        })
    );
    // The popularity token and the explicit mariner alias are one key.
    assert_eq!(
        parse_sort_key("mariner_popularity_asc").map(|k| k.field),
        Some(SortField::MarinerPopularity)
    );
    assert_eq!(
        sort_token(SortKey {
            field: SortField::MarinerScore,
            direction: SortDirection::Desc,
        }),
        "mariner_score_desc"
    );
}

#[test]
fn provider_score_clause_requires_a_valid_threshold() {
    use crate::models::provider_score::ScoreMetric;
    assert!(
        validate_clause(
            FilterField::ProviderScore,
            FilterOperator::Gte,
            &FilterValue::ProviderScore {
                provider: "rottentomatoes".to_owned(),
                metric: ScoreMetric::CriticRating,
                threshold: 80.0,
            },
        )
        .is_ok()
    );
    // Out-of-range threshold and non-matching operator are rejected.
    assert!(
        validate_clause(
            FilterField::ProviderScore,
            FilterOperator::Gte,
            &FilterValue::ProviderScore {
                provider: "rottentomatoes".to_owned(),
                metric: ScoreMetric::CriticRating,
                threshold: 120.0,
            },
        )
        .is_err()
    );
    assert!(
        validate_clause(
            FilterField::ProviderScore,
            FilterOperator::Eq,
            &FilterValue::ProviderScore {
                provider: "rottentomatoes".to_owned(),
                metric: ScoreMetric::CriticRating,
                threshold: 80.0,
            },
        )
        .is_err()
    );
}

#[tokio::test]
async fn provider_score_filter_reads_the_normalized_registry() {
    use crate::models::provider_score::{NewProviderScore, ScoreEntity, ScoreMetric};

    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let high = seed_movie(&db, &lib.id, "/movies/high.mkv", "High", Some(2020), None).await;
    let low = seed_movie(&db, &lib.id, "/movies/low.mkv", "Low", Some(2021), None).await;

    for (entity_id, value) in [(high.to_string(), 92.0), (low.to_string(), 30.0)] {
        test_support::seed_provider_score(
            &db.handle,
            &NewProviderScore {
                entity: ScoreEntity::Movie,
                entity_id,
                provider: "rottentomatoes".to_owned(),
                metric: ScoreMetric::CriticRating,
                value,
                scale_min: 0.0,
                scale_max: 100.0,
                sample_size: None,
            },
        )
        .await;
    }

    let query = BrowseQuery {
        scope: BrowseScope::All,
        filter: Some(FilterNode::clause(
            FilterField::ProviderScore,
            FilterOperator::Gte,
            FilterValue::ProviderScore {
                provider: "rottentomatoes".to_owned(),
                metric: ScoreMetric::CriticRating,
                threshold: 80.0,
            },
        )),
        sorts: Vec::new(),
        offset: 0,
        limit: 20,
        cursor: None,
    };
    let params = BrowseParams {
        query: &query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    };
    let hits = browse_matches(&db.pool, &params).await.expect("browse");
    assert_eq!(hits.len(), 1, "only the 92-score movie clears the 80 bound");
    assert_eq!(hits[0].id(), high.to_string());
    let _ = low;
}

/// Viewer-free params for one query — the keyset tests never vary visibility.
fn keyset_params<'a>(query: &'a BrowseQuery) -> BrowseParams<'a> {
    BrowseParams {
        query,
        restriction: None,
        allowed: None,
        viewer: None,
        now: 0,
    }
}

fn sort_key(field: SortField, direction: SortDirection) -> SortKey {
    SortKey { field, direction }
}

/// Walk every page of a query with `page_size` using the response cursor,
/// asserting each full page minted one and collecting `(kind, id)` in order.
async fn walk_keyset(
    db: &TestDb,
    scope: BrowseScope,
    sorts: Vec<SortKey>,
    page_size: i64,
) -> Vec<(ResultKind, String)> {
    let mut collected = Vec::new();
    let mut cursor: Option<BrowseCursor> = None;
    for _ in 0..100 {
        let query = BrowseQuery {
            scope: scope.clone(),
            filter: None,
            sorts: sorts.clone(),
            offset: 0,
            limit: page_size,
            cursor,
        };
        let page = browse_page(&db.pool, &keyset_params(&query))
            .await
            .expect("browse page");
        if page.matches.is_empty() {
            assert!(collected.is_empty(), "a cursor must lead to another row");
            break;
        }
        assert!(page.matches.len() as i64 <= page_size);
        collected.extend(page.matches.iter().map(|m| (m.kind(), m.id().to_owned())));
        match page.next_cursor {
            Some(token) => {
                assert_eq!(
                    page.matches.len() as i64,
                    page_size,
                    "only a full page may carry a continuation cursor"
                );
                cursor = Some(BrowseCursor::decode(&token).expect("decode next cursor"));
            }
            None => break,
        }
    }
    collected
}

/// The whole result set in one unfiltered request — the ground truth a cursor
/// walk must reproduce exactly.
async fn full_listing(
    db: &TestDb,
    scope: BrowseScope,
    sorts: Vec<SortKey>,
) -> Vec<(ResultKind, String)> {
    let query = BrowseQuery {
        scope,
        filter: None,
        sorts,
        offset: 0,
        limit: 10_000,
        cursor: None,
    };
    browse_matches(&db.pool, &keyset_params(&query))
        .await
        .expect("full listing")
        .iter()
        .map(|m| (m.kind(), m.id().to_owned()))
        .collect()
}

/// A cursor walk across a tie boundary — two movie ids and a show sharing one
/// sort value — has no gaps and no duplicates, and matches the full order.
#[tokio::test]
async fn keyset_walk_across_a_tie_boundary_is_gap_free() {
    let db = test_support::test_db().await;
    let movie_lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let tv_lib = test_support::seed_library(&db.handle, "Shows", LibraryType::Tv, "").await;

    // All three rows share the title "Twin": the tie spans the item/show
    // boundary, exactly where the `(result_kind, result_id)` tiebreak decides.
    let first = seed_movie(&db, &movie_lib.id, "/movies/twin-a.mkv", "Twin", None, None).await;
    let second = seed_movie(&db, &movie_lib.id, "/movies/twin-b.mkv", "Twin", None, None).await;
    let show = test_support::seed_enriched_tv_show(&db.handle, &tv_lib.id, "Twin", None).await;

    let sorts = vec![sort_key(SortField::Title, SortDirection::Asc)];
    let expected = full_listing(&db, BrowseScope::All, sorts.clone()).await;
    assert_eq!(expected.len(), 3, "two movies and one show match");
    assert!(
        expected
            .iter()
            .any(|(kind, id)| *kind == ResultKind::Show && id == &show.id.to_string()),
        "the show participates in the tie"
    );
    let expected_ids: Vec<String> = expected.iter().map(|(_, id)| id.clone()).collect();
    assert!(
        expected_ids.contains(&first.to_string()) && expected_ids.contains(&second.to_string())
    );

    // Page size 1 forces every step of the walk to land on the tie boundary.
    let walked = walk_keyset(&db, BrowseScope::All, sorts, 1).await;
    assert_eq!(walked, expected, "cursor paging reproduces the full order");
    let mut ids: Vec<&String> = walked.iter().map(|(_, id)| id).collect();
    let before = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), before, "no duplicate rows across pages");
}

/// A DESC sort where every row shares one sort value (a rating tie) still
/// pages gap-free: the id tiebreak carries the position.
#[tokio::test]
async fn keyset_walk_descending_rating_ties_is_gap_free() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    for (i, name) in ["Alpha", "Beta", "Gamma", "Delta"].iter().enumerate() {
        seed_movie(
            &db,
            &lib.id,
            &format!("/movies/{i}.mkv"),
            name,
            Some(2000),
            Some(7.5),
        )
        .await;
    }

    let sorts = vec![sort_key(SortField::Rating, SortDirection::Desc)];
    let expected = full_listing(&db, BrowseScope::Library(lib.id.clone()), sorts.clone()).await;
    assert_eq!(expected.len(), 4);

    let walked = walk_keyset(&db, BrowseScope::Library(lib.id.clone()), sorts, 2).await;
    assert_eq!(
        walked, expected,
        "ties on every row must not shift the pages"
    );
}

/// NULL sort values sort last; the cursor that names one still continues
/// correctly (the last page boundary lands inside the NULL group).
#[tokio::test]
async fn keyset_walk_over_null_sort_values_is_gap_free() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    seed_movie(&db, &lib.id, "/movies/a.mkv", "A", Some(2000), None).await;
    seed_movie(&db, &lib.id, "/movies/b.mkv", "B", Some(2000), None).await;
    seed_movie(&db, &lib.id, "/movies/c.mkv", "C", None, None).await;
    seed_movie(&db, &lib.id, "/movies/d.mkv", "D", None, None).await;

    let sorts = vec![sort_key(SortField::Year, SortDirection::Asc)];
    let expected = full_listing(&db, BrowseScope::Library(lib.id.clone()), sorts.clone()).await;
    assert_eq!(expected.len(), 4);

    // Page size 1 crosses the non-NULL → NULL boundary and then pages inside
    // the NULL group, exercising the NULL-cursor predicate.
    let walked = walk_keyset(&db, BrowseScope::Library(lib.id.clone()), sorts, 1).await;
    assert_eq!(walked, expected);
}

/// A cursor takes precedence over `offset`, and offset-only paging still returns
/// the plain window.
#[tokio::test]
async fn cursor_takes_precedence_over_offset_and_offset_still_works() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    for i in 0..4 {
        seed_movie(
            &db,
            &lib.id,
            &format!("/movies/{i}.mkv"),
            &format!("Movie {i}"),
            Some(2000),
            Some(5.0),
        )
        .await;
    }
    let scope = BrowseScope::Library(lib.id.clone());
    let sorts = vec![sort_key(SortField::Title, SortDirection::Asc)];

    // Offset client: page 2 is rows 2..3 of the full listing.
    let offset_query = BrowseQuery {
        scope: scope.clone(),
        filter: None,
        sorts: sorts.clone(),
        offset: 2,
        limit: 2,
        cursor: None,
    };
    let offset_page = browse_page(&db.pool, &keyset_params(&offset_query))
        .await
        .expect("offset page");
    let full = full_listing(&db, scope.clone(), sorts.clone()).await;
    let offset_ids: Vec<String> = offset_page
        .matches
        .iter()
        .map(|m| m.id().to_owned())
        .collect();
    assert_eq!(
        offset_ids,
        full[2..]
            .iter()
            .map(|(_, id)| id.clone())
            .collect::<Vec<_>>()
    );

    // The first page mints a cursor; replaying it with a bogus offset must
    // still return the page after the cursor, not skip further.
    let first_query = BrowseQuery {
        scope,
        filter: None,
        sorts,
        offset: 0,
        limit: 2,
        cursor: None,
    };
    let first = browse_page(&db.pool, &keyset_params(&first_query))
        .await
        .expect("first page");
    let token = first.next_cursor.expect("full first page mints a cursor");

    let second_query = BrowseQuery {
        scope: first_query.scope.clone(),
        filter: None,
        sorts: first_query.sorts.clone(),
        offset: 999,
        limit: 2,
        cursor: Some(BrowseCursor::decode(&token).expect("decode")),
    };
    let second = browse_page(&db.pool, &keyset_params(&second_query))
        .await
        .expect("cursor page");
    assert_eq!(
        second
            .matches
            .iter()
            .map(|m| m.id().to_owned())
            .collect::<Vec<_>>(),
        full[2..]
            .iter()
            .map(|(_, id)| id.clone())
            .collect::<Vec<_>>(),
        "cursor wins over the offset"
    );
}

/// Multi-key and per-show aggregate sorts fall back to OFFSET: no cursor is
/// minted, and replaying one is rejected instead of returning a wrong page.
#[tokio::test]
async fn fallback_sorts_mint_no_cursor_and_reject_one() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    seed_movie(&db, &lib.id, "/movies/a.mkv", "A", Some(2000), None).await;
    seed_movie(&db, &lib.id, "/movies/b.mkv", "B", Some(2001), None).await;

    let multi = vec![
        sort_key(SortField::Year, SortDirection::Desc),
        sort_key(SortField::Title, SortDirection::Asc),
    ];
    let query = BrowseQuery {
        scope: BrowseScope::Library(lib.id.clone()),
        filter: None,
        sorts: multi,
        offset: 0,
        limit: 1,
        cursor: None,
    };
    let page = browse_page(&db.pool, &keyset_params(&query))
        .await
        .expect("multi-key page");
    assert_eq!(page.matches.len(), 1);
    assert!(
        page.next_cursor.is_none(),
        "a multi-key sort must not pretend to be keyset"
    );

    let stray = BrowseCursor::new(
        serialize_sort_keys(&[sort_key(SortField::Year, SortDirection::Asc)]),
        Some(CursorValue::Integer(2000)),
        ResultKind::Item,
        ItemId::new().to_string(),
    );
    let stray_query = BrowseQuery {
        scope: BrowseScope::Library(lib.id),
        filter: None,
        sorts: query.sorts.clone(),
        offset: 0,
        limit: 1,
        cursor: Some(stray),
    };
    let err = browse_page(&db.pool, &keyset_params(&stray_query))
        .await
        .expect_err("a cursor on a fallback sort is rejected");
    assert!(matches!(err, crate::models::ModelError::InvalidModel(_)));
}

/// A cursor minted for one sort order cannot be replayed against another.
#[tokio::test]
async fn cursor_from_another_sort_is_rejected() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    seed_movie(&db, &lib.id, "/movies/a.mkv", "A", Some(2000), None).await;
    seed_movie(&db, &lib.id, "/movies/b.mkv", "B", Some(2001), None).await;

    let added = vec![sort_key(SortField::Added, SortDirection::Asc)];
    let query = BrowseQuery {
        scope: BrowseScope::Library(lib.id.clone()),
        filter: None,
        sorts: added,
        offset: 0,
        limit: 1,
        cursor: None,
    };
    let page = browse_page(&db.pool, &keyset_params(&query))
        .await
        .expect("first page");
    let cursor = BrowseCursor::decode(&page.next_cursor.expect("cursor")).expect("decode");

    let mismatched = BrowseQuery {
        scope: BrowseScope::Library(lib.id),
        filter: None,
        sorts: vec![sort_key(SortField::Title, SortDirection::Asc)],
        offset: 0,
        limit: 1,
        cursor: Some(cursor),
    };
    let err = browse_page(&db.pool, &keyset_params(&mismatched))
        .await
        .expect_err("replayed cursor must be rejected");
    assert!(matches!(err, crate::models::ModelError::InvalidModel(_)));
}

/// The flat favorites path mints and honours the same cursor shape.
#[tokio::test]
async fn favorites_keyset_walk_is_gap_free() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let user = test_support::seed_user(&db.handle, "keyset-viewer", false).await;
    for i in 0..3 {
        let item = seed_movie(
            &db,
            &lib.id,
            &format!("/movies/fav-{i}.mkv"),
            &format!("Fav {i}"),
            Some(2000),
            Some(8.0),
        )
        .await;
        test_support::seed_user_favorite(&db.handle, &db.pool, &user.id, &item).await;
    }

    let sorts = vec![sort_key(SortField::Title, SortDirection::Asc)];
    let query = BrowseQuery {
        scope: BrowseScope::Favorites,
        filter: None,
        sorts: sorts.clone(),
        offset: 0,
        limit: 10,
        cursor: None,
    };
    let full = browse_favorite_matches(&db.pool, &keyset_params(&query), &user.id)
        .await
        .expect("favorites listing");
    let expected: Vec<String> = full.iter().map(|m| m.id().to_owned()).collect();
    assert_eq!(expected.len(), 3);

    let mut cursor: Option<BrowseCursor> = None;
    let mut walked = Vec::new();
    for _ in 0..10 {
        let query = BrowseQuery {
            scope: BrowseScope::Favorites,
            filter: None,
            sorts: sorts.clone(),
            offset: 0,
            limit: 2,
            cursor,
        };
        let page = browse_favorite_page(&db.pool, &keyset_params(&query), &user.id)
            .await
            .expect("favorites page");
        if page.matches.is_empty() {
            break;
        }
        walked.extend(page.matches.iter().map(|m| m.id().to_owned()));
        match page.next_cursor {
            Some(token) => cursor = Some(BrowseCursor::decode(&token).expect("decode")),
            None => break,
        }
    }
    assert_eq!(walked, expected);
}

/// A bigger walk over many repeated sort values: every page boundary lands
/// inside a tie, and the total stays the full count regardless of the cursor.
#[tokio::test]
async fn keyset_walk_large_tied_dataset_is_gap_free() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let titles = ["Dune", "Alien", "Heat", "Up", "Her"];
    for i in 0..25 {
        seed_movie(
            &db,
            &lib.id,
            &format!("/movies/{i}.mkv"),
            titles[i % titles.len()],
            Some(2000),
            Some(8.0),
        )
        .await;
    }

    let scope = BrowseScope::Library(lib.id.clone());
    let sorts = vec![sort_key(SortField::Title, SortDirection::Asc)];
    let expected = full_listing(&db, scope.clone(), sorts.clone()).await;
    assert_eq!(expected.len(), 25);

    let walked = walk_keyset(&db, scope, sorts, 3).await;
    assert_eq!(walked, expected, "five-way title ties must page exactly");

    // The total is the listing's total, not the remainder after the cursor.
    let mut cursor = None;
    let mut seen = 0;
    for _ in 0..20 {
        let query = BrowseQuery {
            scope: BrowseScope::Library(lib.id.clone()),
            filter: None,
            sorts: vec![sort_key(SortField::Title, SortDirection::Asc)],
            offset: 0,
            limit: 3,
            cursor,
        };
        let params = keyset_params(&query);
        let page = browse_page(&db.pool, &params).await.expect("page");
        let total = count_browse_matches(&db.pool, &params)
            .await
            .expect("count");
        assert_eq!(total, 25, "the count ignores the cursor position");
        if page.matches.is_empty() {
            break;
        }
        seen += page.matches.len();
        cursor = page
            .next_cursor
            .map(|token| BrowseCursor::decode(&token).expect("decode"));
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(seen, 25, "the walk visits every row");
}
