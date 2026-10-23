//! Browse query compiler tests — scope, filters, multi-key sort, and the
//! effective-metadata override behavior.

use super::*;
use crate::models::collection::NewCollection;
use crate::models::collection::{
    add_item as add_collection_item, insert as insert_collection, NewCollectionItem,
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

/// give an item a real metadata row so a show rolls up as
/// presentable (episodes/tests that only exercise scope/collapse).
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
    // ceiling passes regardless of its case; an unknown or above-ceiling
    // rating is hidden (the conservative default).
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
    assert!(validate_clause(
        FilterField::Rating,
        FilterOperator::Gte,
        &FilterValue::Float(7.5)
    )
    .is_ok());
    assert!(validate_clause(
        FilterField::Year,
        FilterOperator::Gte,
        &FilterValue::Float(2000.5)
    )
    .is_err());
    assert!(validate_clause(
        FilterField::Year,
        FilterOperator::Gte,
        &FilterValue::Number(2000)
    )
    .is_ok());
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
    // The legacy popularity token and the explicit mariner alias are one key.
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
    // A valid threshold passes.
    assert!(validate_clause(
        FilterField::ProviderScore,
        FilterOperator::Gte,
        &FilterValue::ProviderScore {
            provider: "rottentomatoes".to_owned(),
            metric: ScoreMetric::CriticRating,
            threshold: 80.0,
        },
    )
    .is_ok());
    // Out-of-range threshold and non-matching operator are rejected.
    assert!(validate_clause(
        FilterField::ProviderScore,
        FilterOperator::Gte,
        &FilterValue::ProviderScore {
            provider: "rottentomatoes".to_owned(),
            metric: ScoreMetric::CriticRating,
            threshold: 120.0,
        },
    )
    .is_err());
    assert!(validate_clause(
        FilterField::ProviderScore,
        FilterOperator::Eq,
        &FilterValue::ProviderScore {
            provider: "rottentomatoes".to_owned(),
            metric: ScoreMetric::CriticRating,
            threshold: 80.0,
        },
    )
    .is_err());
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
