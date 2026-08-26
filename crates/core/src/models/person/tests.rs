use crate::models::error::ModelError;
use crate::write_actor::WriteActorHandle;
use uuid::Uuid;

use super::*;
use crate::domain::{LibraryId, PersonId};
use crate::models::library::{insert as insert_lib, Library, LibraryType, NewLibrary};
use crate::models::media_item::{self, NewMediaItem};
use crate::models::tv_season::{NewTvSeason, TvSeason};
use crate::models::tv_show::NewTvShow;
use crate::test_support::{self, now_secs};

fn now() -> i64 {
    now_secs()
}

async fn insert_test_library(handle: &WriteActorHandle) -> Library {
    let t = now();
    insert_lib(
        handle,
        &NewLibrary {
            name: format!("test_lib_person_{}", t),
            r#type: LibraryType::Movie,
            path: String::new(),
            trickplay_enabled: true,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library")
}

async fn insert_test_item(
    handle: &WriteActorHandle,
    library_id: LibraryId,
    path: &str,
) -> media_item::MediaItem {
    let t = now();
    media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(library_id)
            .path(path.to_owned())
            .size(1024)
            .mtime(t)
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert item")
}

/// Seed a TV library, show, season, and an episode — the fixture the
/// aggregation tests roll up.
async fn seed_tv_episode(
    handle: &WriteActorHandle,
    library_id: LibraryId,
    season: &TvSeason,
    path: &str,
    episode_number: i64,
    t: i64,
) -> media_item::MediaItem {
    media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(library_id)
            .path(path.to_owned())
            .size(1024)
            .mtime(t)
            .season_id(Some(season.id.clone()))
            .episode_number(Some(episode_number))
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

/// The show/season cast+crew rollup (ADR-067 read-only presentation): cast is
/// deduped by person and ordered by episode-appearance count with distinct
/// character names merged; crew is deduped by (person, job).
#[tokio::test]
async fn aggregated_cast_and_crew_for_show_dedup_and_order_by_appearances() {
    let db = test_support::test_db().await;
    let handle = &db.handle;
    let t = now();

    let lib = insert_lib(
        handle,
        &NewLibrary {
            name: format!("tv_{}", t),
            r#type: LibraryType::Tv,
            path: String::new(),
            trickplay_enabled: true,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert tv library");
    let show = test_support::insert_tv_show(
        handle,
        &NewTvShow {
            library_id: lib.id.clone(),
            title: "The Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    let season = test_support::insert_tv_season(
        handle,
        &NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");
    let ep1 = seed_tv_episode(handle, lib.id.clone(), &season, "/s1e1.mkv", 1, t).await;
    let ep2 = seed_tv_episode(handle, lib.id.clone(), &season, "/s1e2.mkv", 2, t).await;

    let keanu = test_support::seed_person(handle, "Keanu Reeves").await;
    let lauren = test_support::seed_person(handle, "Lauren Hill").await;

    // Keanu on both episodes (different characters), Lauren on one.
    test_support::credit_as_cast(
        handle,
        &crate::models::person::NewMediaItemCast {
            media_item_id: ep1.id.clone(),
            person_id: keanu.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit keanu ep1");
    test_support::credit_as_cast(
        handle,
        &crate::models::person::NewMediaItemCast {
            media_item_id: ep2.id.clone(),
            person_id: keanu.id.clone(),
            character_name: Some("Thomas Anderson".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit keanu ep2");
    test_support::credit_as_cast(
        handle,
        &crate::models::person::NewMediaItemCast {
            media_item_id: ep1.id.clone(),
            person_id: lauren.id.clone(),
            character_name: None,
            billing_order: Some(2),
            created_at: t,
        },
    )
    .await
    .expect("credit lauren");

    let cast = find_aggregated_cast_for_show(&db.pool, show.id.clone())
        .await
        .expect("aggregated cast");
    assert_eq!(cast.len(), 2);
    assert_eq!(cast[0].person_id, keanu.id, "most-appearing actor first");
    assert_eq!(cast[0].appearances, 2);
    let chars = cast[0].characters.as_deref().expect("merged characters");
    assert!(chars.contains("Neo") && chars.contains("Thomas Anderson"));
    assert_eq!(cast[1].person_id, lauren.id);
    assert_eq!(cast[1].appearances, 1);

    // The season-scoped rollup matches here (one season, all episodes).
    let season_cast = find_aggregated_cast_for_season(&db.pool, season.id.clone())
        .await
        .expect("season cast");
    assert_eq!(season_cast.len(), 2);
    assert_eq!(season_cast[0].person_id, keanu.id);

    // Crew: Keanu directs both episodes and produces one — two deduped rows.
    for ep in [&ep1, &ep2] {
        test_support::credit_as_crew(
            handle,
            &crate::models::person::NewMediaItemCrew {
                media_item_id: ep.id.clone(),
                person_id: keanu.id.clone(),
                job: "Director".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("credit director");
    }
    test_support::credit_as_crew(
        handle,
        &crate::models::person::NewMediaItemCrew {
            media_item_id: ep1.id.clone(),
            person_id: keanu.id.clone(),
            job: "Producer".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("credit producer");

    let crew = find_aggregated_crew_for_show(&db.pool, show.id.clone())
        .await
        .expect("aggregated crew");
    assert_eq!(crew.len(), 2, "Director + Producer, one row each");
    let director = crew
        .iter()
        .find(|c| c.job == "Director")
        .expect("director row");
    assert_eq!(director.appearances, 2);
    let producer = crew
        .iter()
        .find(|c| c.job == "Producer")
        .expect("producer row");
    assert_eq!(producer.appearances, 1);

    let season_crew = find_aggregated_crew_for_season(&db.pool, season.id)
        .await
        .expect("season crew");
    assert_eq!(season_crew.len(), 2);
}

#[tokio::test]
async fn insert_and_find_person() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let person = test_support::insert_person(
        &db.handle,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: Some("tmdb-6384".to_owned()),
            headshot_url: Some("https://example.com/keanu.jpg".to_owned()),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert person");

    assert_eq!(person.name, "Keanu Reeves");
    assert_eq!(person.provider_id.as_deref(), Some("tmdb-6384"));
    assert!(Uuid::parse_str(person.id.as_str()).is_ok());

    let found = find_by_id(&pool, person.id.clone())
        .await
        .expect("find by id");
    assert_eq!(found, person);
}

#[tokio::test]
async fn find_by_id_returns_not_found_for_nonexistent_id() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let missing = PersonId::new();
    let result = find_by_id(&pool, missing.clone()).await;
    assert!(result.is_err());
    match result.unwrap_err() {
        ModelError::PersonNotFound(msg) => assert!(msg.contains(&missing.to_string())),
        e => panic!("expected PersonNotFound, got {e:?}"),
    }
}

#[tokio::test]
async fn find_all_returns_people_ordered_by_name() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    test_support::seed_person(&db.handle, "Zoe Saldana").await;

    test_support::seed_person(&db.handle, "Al Pacino").await;

    let all = find_all(&pool).await.expect("find all");
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].name, "Al Pacino");
    assert_eq!(all[1].name, "Zoe Saldana");
}

#[tokio::test]
async fn find_by_name_returns_person_when_found() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    test_support::seed_person(&db.handle, "Scarlett Johansson").await;

    let found = find_by_name(&pool, "Scarlett Johansson")
        .await
        .expect("find by name");
    assert!(found.is_some());
    assert_eq!(found.unwrap().name, "Scarlett Johansson");
}

#[tokio::test]
async fn find_by_name_returns_none_when_not_found() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let found = find_by_name(&pool, "No Such Person")
        .await
        .expect("find by name");
    assert!(found.is_none());
}

#[tokio::test]
async fn delete_person_succeeds() {
    let db = test_support::test_db().await;

    let person = test_support::seed_person(&db.handle, "Temp Person").await;

    delete(&db.handle, person.id.clone()).await.expect("delete");
    let result = find_by_id(&db.pool, person.id).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn delete_nonexistent_person_is_noop() {
    let db = test_support::test_db().await;
    delete(&db.handle, PersonId::new())
        .await
        .expect("delete nonexistent");
}

#[tokio::test]
async fn credit_person_as_cast_with_character() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Keanu Reeves").await;

    let cast = test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit as cast");

    assert_eq!(cast.media_item_id, item.id);
    assert_eq!(cast.person_id, person.id);
    assert_eq!(cast.character_name.as_deref(), Some("Neo"));
    assert_eq!(cast.billing_order, Some(1));

    let cast_list = find_cast_for_item(&pool, item.id).await.expect("find cast");
    assert_eq!(cast_list.len(), 1);
    assert_eq!(cast_list[0].name, "Keanu Reeves");
    assert_eq!(cast_list[0].character_name.as_deref(), Some("Neo"));
}

#[tokio::test]
async fn credit_person_as_cast_without_character_name() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/unknown.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Extra Actor").await;

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: None,
            billing_order: Some(5),
            created_at: t,
        },
    )
    .await
    .expect("credit as cast");

    let cast_list = find_cast_for_item(&pool, item.id).await.expect("find cast");
    assert_eq!(cast_list.len(), 1);
    assert_eq!(cast_list[0].character_name, None);
}

#[tokio::test]
async fn cast_ordered_by_billing_order() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person1 = test_support::seed_person(&db.handle, "Keanu Reeves").await;

    let person2 = test_support::seed_person(&db.handle, "Carrie-Anne Moss").await;

    // Insert out of billing order.
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person2.id,
            character_name: Some("Trinity".to_owned()),
            billing_order: Some(2),
            created_at: t,
        },
    )
    .await
    .expect("credit p2");

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person1.id,
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit p1");

    let cast_list = find_cast_for_item(&pool, item.id).await.expect("find cast");
    assert_eq!(cast_list.len(), 2);
    assert_eq!(cast_list[0].name, "Keanu Reeves"); // billing_order 1
    assert_eq!(cast_list[1].name, "Carrie-Anne Moss"); // billing_order 2
}

#[tokio::test]
async fn same_actor_different_characters_on_same_item() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/nutty_professor.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Eddie Murphy").await;

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Sherman Klump".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit as sherman");

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Buddy Love".to_owned()),
            billing_order: Some(2),
            created_at: t,
        },
    )
    .await
    .expect("credit as buddy");

    let cast_list = find_cast_for_item(&pool, item.id).await.expect("find cast");
    assert_eq!(cast_list.len(), 2);
}

#[tokio::test]
async fn duplicate_cast_credit_rejected() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Keanu Reeves").await;

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("first credit");

    let result = test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await;

    assert!(result.is_err());
}

#[tokio::test]
async fn credit_as_cast_rejects_negative_billing_order() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Keanu Reeves").await;

    let result = test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(-1),
            created_at: t,
        },
    )
    .await;

    assert!(result.is_err());
}

#[tokio::test]
async fn null_billing_order_sorts_last() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person1 = test_support::seed_person(&db.handle, "Extra Actor").await;

    let person2 = test_support::seed_person(&db.handle, "Keanu Reeves").await;

    // Extra with no billing order (NULL).
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person1.id,
            character_name: Some("Background #3".to_owned()),
            billing_order: None,
            created_at: t,
        },
    )
    .await
    .expect("credit extra");

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person2.id,
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit keanu");

    let cast = find_cast_for_item(&pool, item.id).await.expect("find cast");
    assert_eq!(cast.len(), 2);
    // Keanu (billing_order=1) should come first, NULL last.
    assert_eq!(cast[0].name, "Keanu Reeves");
    assert_eq!(cast[1].name, "Extra Actor");
    assert!(cast[1].billing_order.is_none());
}

#[tokio::test]
async fn uncredit_cast_removes_existing_credit() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Keanu Reeves").await;

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit");

    let removed = test_support::uncredit_cast(
        &db.handle,
        &pool,
        &UncreditCastParams {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Neo"),
        },
    )
    .await
    .expect("uncredit");

    assert!(removed);
    let cast = find_cast_for_item(&pool, item.id).await.expect("find cast");
    assert!(cast.is_empty());
}

#[tokio::test]
async fn uncredit_cast_returns_false_for_nonexistent_credit() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;

    let removed = test_support::uncredit_cast(
        &db.handle,
        &pool,
        &UncreditCastParams {
            media_item_id: item.id.clone(),
            person_id: PersonId::new(),
            character_name: Some("Nobody"),
        },
    )
    .await
    .expect("uncredit");

    assert!(!removed);
}

#[tokio::test]
async fn uncredit_cast_with_null_character_name() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/unknown.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Extra").await;

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: None,
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit");

    let removed = test_support::uncredit_cast(
        &db.handle,
        &pool,
        &UncreditCastParams {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: None,
        },
    )
    .await
    .expect("uncredit");

    assert!(removed);
}

#[tokio::test]
async fn uncredit_cast_with_null_only_removes_one_when_duplicates_exist() {
    // SQLite UNIQUE treats NULLs as distinct, so two credit_as_cast calls
    // with character_name=None for the same (media_item_id, person_id) both
    // succeed. uncredit_cast must only remove one row (LIMIT 1 guard).
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/unknown.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Extra").await;

    // Insert two NULL-character credits (both succeed due to SQLite NULL behavior).
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: None,
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("first credit");

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: None,
            billing_order: Some(2),
            created_at: t,
        },
    )
    .await
    .expect("second credit");

    let cast_before = find_cast_for_item(&pool, item.id.clone())
        .await
        .expect("find cast");
    assert_eq!(
        cast_before.len(),
        2,
        "both NULL-character credits should exist"
    );

    // Uncredit — should only remove one.
    let removed = test_support::uncredit_cast(
        &db.handle,
        &pool,
        &UncreditCastParams {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: None,
        },
    )
    .await
    .expect("uncredit");

    assert!(removed);
    let cast_after = find_cast_for_item(&pool, item.id.clone())
        .await
        .expect("find cast");
    assert_eq!(
        cast_after.len(),
        1,
        "only one NULL-character credit should remain"
    );
}

#[tokio::test]
async fn credit_person_as_crew_with_job() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Christopher Nolan").await;

    let crew = test_support::credit_as_crew(
        &db.handle,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Director".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("credit as crew");

    assert_eq!(crew.job, "Director");

    let crew_list = find_crew_for_item(&pool, item.id).await.expect("find crew");
    assert_eq!(crew_list.len(), 1);
    assert_eq!(crew_list[0].name, "Christopher Nolan");
    assert_eq!(crew_list[0].job, "Director");
}

#[tokio::test]
async fn same_person_multiple_crew_roles_on_same_item() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Christopher Nolan").await;

    test_support::credit_as_crew(
        &db.handle,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Director".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("director");

    test_support::credit_as_crew(
        &db.handle,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Writer".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("writer");

    let crew_list = find_crew_for_item(&pool, item.id).await.expect("find crew");
    assert_eq!(crew_list.len(), 2);
    let jobs: Vec<&str> = crew_list.iter().map(|c| c.job.as_str()).collect();
    assert!(jobs.contains(&"Director"));
    assert!(jobs.contains(&"Writer"));
}

#[tokio::test]
async fn duplicate_crew_credit_rejected() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Christopher Nolan").await;

    test_support::credit_as_crew(
        &db.handle,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Director".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("first credit");

    let result = test_support::credit_as_crew(
        &db.handle,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Director".to_owned(),
            created_at: t,
        },
    )
    .await;

    assert!(result.is_err());
}

#[tokio::test]
async fn uncredit_crew_removes_existing_credit() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Christopher Nolan").await;

    test_support::credit_as_crew(
        &db.handle,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Director".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("credit");

    let removed = test_support::uncredit_crew(
        &db.handle,
        &UncreditCrewParams {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Director",
        },
    )
    .await
    .expect("uncredit");

    assert!(removed);
    let crew = find_crew_for_item(&pool, item.id).await.expect("find crew");
    assert!(crew.is_empty());
}

#[tokio::test]
async fn uncredit_crew_returns_false_for_nonexistent_credit() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;

    let removed = test_support::uncredit_crew(
        &db.handle,
        &UncreditCrewParams {
            media_item_id: item.id.clone(),
            person_id: PersonId::new(),
            job: "Gaffer",
        },
    )
    .await
    .expect("uncredit");

    assert!(!removed);
}

#[tokio::test]
async fn deleting_media_item_removes_cast_credits_but_not_person() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Keanu Reeves").await;

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit");

    media_item::delete(&db.handle, item.id.clone())
        .await
        .expect("delete item");

    // Cast credits should be gone.
    let cast = find_cast_for_item(&pool, item.id).await.expect("find cast");
    assert!(cast.is_empty());

    // Person should still exist.
    let found = find_by_id(&pool, person.id).await.expect("find person");
    assert_eq!(found.name, "Keanu Reeves");
}

#[tokio::test]
async fn deleting_person_cascades_cast_and_crew_credits() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Keanu Reeves").await;

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("cast");

    test_support::credit_as_crew(
        &db.handle,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Stunt Coordinator".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("crew");

    delete(&db.handle, person.id).await.expect("delete person");

    // Item should still exist.
    let found_item = media_item::find_by_id(&pool, item.id.clone()).await;
    assert!(found_item.is_ok());

    // Cast should be gone.
    let cast = find_cast_for_item(&pool, item.id).await.expect("find cast");
    assert!(cast.is_empty());
}

#[tokio::test]
async fn batch_fetch_cast_for_multiple_items() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item1 = insert_test_item(&db.handle, lib.id.clone(), "/movies/example_title.mkv").await;
    let item2 = insert_test_item(&db.handle, lib.id, "/movies/john_wick.mkv").await;
    let t = now();

    let keanu = test_support::seed_person(&db.handle, "Keanu Reeves").await;

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item1.id.clone(),
            person_id: keanu.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit matrix");

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item2.id.clone(),
            person_id: keanu.id.clone(),
            character_name: Some("John Wick".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit wick");

    let map = find_cast_for_items_batch(&pool, &[item1.id.clone(), item2.id.clone()])
        .await
        .expect("batch fetch");

    assert_eq!(map.len(), 2);
    assert_eq!(map[&item1.id][0].character_name.as_deref(), Some("Neo"));
    assert_eq!(
        map[&item2.id][0].character_name.as_deref(),
        Some("John Wick")
    );
}

#[tokio::test]
async fn count_credits_by_person_counts_both_cast_and_crew() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Keanu Reeves").await;

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("cast");

    test_support::credit_as_crew(
        &db.handle,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Producer".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("crew");

    let count = count_credits_by_person(&pool, person.id)
        .await
        .expect("count");
    assert_eq!(count, 2);
}

#[tokio::test]
async fn count_credits_by_person_zero_when_no_credits() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    let person = test_support::seed_person(&db.handle, "Unknown Person").await;

    let count = count_credits_by_person(&pool, person.id)
        .await
        .expect("count");
    assert_eq!(count, 0);
}

#[tokio::test]
async fn count_credits_by_people_batch_works() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let keanu = test_support::seed_person(&db.handle, "Keanu Reeves").await;

    let moss = test_support::seed_person(&db.handle, "Carrie-Anne Moss").await;

    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: keanu.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit");

    let counts = count_credits_by_people_batch(&pool, &[keanu.id.clone(), moss.id.clone()])
        .await
        .expect("batch count");

    assert_eq!(counts.get(&keanu.id).copied().unwrap_or(0), 1);
    assert_eq!(counts.get(&moss.id).copied().unwrap_or(0), 0);
}

#[tokio::test]
async fn count_items_by_person_deduplicates_cast_and_crew() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Keanu Reeves").await;

    // Same person is both cast and crew on the same item.
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Neo".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("cast");

    test_support::credit_as_crew(
        &db.handle,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Producer".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("crew");

    // Should count as 1 distinct item, not 2.
    let count = count_items_by_person(&pool, person.id, None)
        .await
        .expect("count");
    assert_eq!(count, 1);
}

#[tokio::test]
async fn count_items_by_person_respects_content_restriction() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let allowed = insert_test_item(&db.handle, lib.id.clone(), "/movies/good.mkv").await;
    let restricted = insert_test_item(&db.handle, lib.id, "/movies/scary.mkv").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Dual Role").await;

    for item_id in [allowed.id, restricted.id.clone()] {
        test_support::credit_as_cast(
            &db.handle,
            &NewMediaItemCast {
                media_item_id: item_id,
                person_id: person.id.clone(),
                character_name: Some("Role".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("cast");
    }

    // The restricted item carries an R rating; the other has none.
    test_support::insert_media_metadata(
        &db.handle,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(restricted.id)
            .title("Scary".to_owned())
            .content_rating(Some("R".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");

    let restriction = crate::parental::ContentRestriction::from_max_rating("PG-13");
    let filtered = count_items_by_person(&pool, person.id.clone(), Some(&restriction))
        .await
        .expect("filtered count");
    assert_eq!(
        filtered, 1,
        "restricted item must not count towards the total"
    );

    let unfiltered = count_items_by_person(&pool, person.id, None)
        .await
        .expect("unfiltered count");
    assert_eq!(unfiltered, 2);
}

#[tokio::test]
async fn find_by_names_returns_existing_persons() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let _p1 = test_support::insert_person(
        &db.handle,
        &NewPerson {
            name: "alice".into(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert alice");

    let _p2 = test_support::insert_person(
        &db.handle,
        &NewPerson {
            name: "bob".into(),
            provider_id: Some("bob-1".into()),
            headshot_url: Some("bob.jpg".into()),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert bob");

    let names: Vec<String> = vec!["alice".into(), "charlie".into(), "bob".into()];
    let found = find_by_names(&pool, &names).await.expect("batch lookup");

    assert_eq!(found.len(), 2);
    let found_names: Vec<&str> = found.iter().map(|p| p.name.as_str()).collect();
    assert!(found_names.contains(&"alice"));
    assert!(found_names.contains(&"bob"));
    assert!(!found_names.contains(&"charlie"));

    let bob = found.iter().find(|p| p.name == "bob").unwrap();
    assert_eq!(bob.provider_id.as_deref(), Some("bob-1"));
    assert_eq!(bob.headshot_url.as_deref(), Some("bob.jpg"));
}

#[tokio::test]
async fn find_by_names_empty_input_returns_empty() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let found = find_by_names(&pool, &[]).await.expect("empty lookup");
    assert!(found.is_empty());
}

#[tokio::test]
async fn insert_batch_creates_multiple_persons() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let persons = vec![
        NewPerson {
            name: "dave".into(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
        NewPerson {
            name: "eve".into(),
            provider_id: Some("eve-1".into()),
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    ];

    let inserted = test_support::insert_persons_batch(&db.handle, &persons)
        .await
        .expect("batch insert");
    assert_eq!(inserted.len(), 2);

    let found = find_by_names(&pool, &["dave".into(), "eve".into()])
        .await
        .expect("verify");
    assert_eq!(found.len(), 2);
}

#[tokio::test]
async fn insert_batch_empty_input_returns_empty() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    let inserted = test_support::insert_persons_batch(&db.handle, &[])
        .await
        .expect("empty batch");
    assert!(inserted.is_empty());
}

#[tokio::test]
async fn cast_and_crew_batch_credits_work() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/test/batch_credit.mkv").await;

    let person = test_support::insert_person(
        &db.handle,
        &NewPerson {
            name: "actor1".into(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert person");

    let cast_credits = vec![NewMediaItemCast {
        media_item_id: item.id.clone(),
        person_id: person.id.clone(),
        character_name: Some("Hero".into()),
        billing_order: Some(0),
        created_at: t,
    }];
    test_support::credit_as_cast_batch(&db.handle, &cast_credits)
        .await
        .expect("batch cast");

    let crew_credits = vec![NewMediaItemCrew {
        media_item_id: item.id.clone(),
        person_id: person.id.clone(),
        job: "Director".into(),
        created_at: t,
    }];
    test_support::credit_as_crew_batch(&db.handle, &crew_credits)
        .await
        .expect("batch crew");

    let cast = find_cast_for_item(&pool, item.id.clone())
        .await
        .expect("find cast");
    assert_eq!(cast.len(), 1);
    assert_eq!(cast[0].character_name.as_deref(), Some("Hero"));

    let crew = find_crew_for_item(&pool, item.id).await.expect("find crew");
    assert_eq!(crew.len(), 1);
    assert_eq!(crew[0].job, "Director");
}

#[tokio::test]
async fn cast_batch_empty_input_is_noop() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    test_support::credit_as_cast_batch(&db.handle, &[])
        .await
        .expect("empty cast batch");
}

#[tokio::test]
async fn crew_batch_empty_input_is_noop() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    test_support::credit_as_crew_batch(&db.handle, &[])
        .await
        .expect("empty crew batch");
}
