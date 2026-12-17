use crate::models::error::ModelError;
use crate::write_actor::WriteActorHandle;
use uuid::Uuid;

use super::*;
use crate::models::library::{Library, LibraryType, NewLibrary, insert as insert_lib};
use crate::models::media_item::{self, NewMediaItem};
use crate::models::tv_season::{NewTvSeason, TvSeason};
use crate::models::tv_show::NewTvShow;
use crate::test_support::{self, now_secs};
use crate::{ItemId, LibraryId, PersonId};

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
            language: None,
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

/// Give an item a metadata row — credits listings only surface items with one.
async fn insert_test_metadata(handle: &WriteActorHandle, item_id: ItemId, title: &str) {
    let t = now();
    test_support::insert_media_metadata(
        handle,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(item_id)
            .title(title.to_owned())
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");
}

/// Seed a TV library, show, season, and one episode.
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

/// The show/season rollup: cast deduped by person and ordered by episode count
/// with character names merged; crew deduped by (person, job).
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
            language: None,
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

    let season_cast = find_aggregated_cast_for_season(&db.pool, season.id.clone())
        .await
        .expect("season cast");
    assert_eq!(season_cast.len(), 2);
    assert_eq!(season_cast[0].person_id, keanu.id);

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
async fn deleting_person_cascades_localized_name_rows() {
    use crate::write_actor::{SqlValue, TableName, WritePriority};

    let db = test_support::test_db().await;
    let person = test_support::seed_person(&db.handle, "Localized Actor").await;
    let t = now();
    db.handle
        .insert(
            WritePriority::Low,
            TableName::PersonTranslations,
            vec![
                "person_id",
                "language",
                "field",
                "value",
                "normalized_value",
                "source",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(person.id.to_string()),
                SqlValue::text("ar"),
                SqlValue::text("name"),
                SqlValue::text("ممثل"),
                SqlValue::text(mariner_types::normalize_name("ممثل")),
                SqlValue::text("tmdb"),
                SqlValue::integer(t),
                SqlValue::integer(t),
            ],
        )
        .await
        .expect("insert translation");

    delete(&db.handle, person.id.clone())
        .await
        .expect("delete person");

    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM person_translations WHERE person_id = ?1")
            .bind(person.id.to_string())
            .fetch_one(&db.pool)
            .await
            .expect("count translations");
    assert_eq!(
        remaining, 0,
        "deleting a person cascades their translation rows"
    );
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
    // SQLite UNIQUE treats NULLs as distinct, so two credit_as_cast calls with
    // character_name=None for one (item, person) both succeed; uncredit must
    // remove only one row (the LIMIT 1 guard).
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

    let cast = find_cast_for_item(&pool, item.id).await.expect("find cast");
    assert!(cast.is_empty());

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

    let found_item = media_item::find_by_id(&pool, item.id.clone()).await;
    assert!(found_item.is_ok());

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
async fn count_unique_credits_counts_cast_and_crew_once_per_title() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    insert_test_metadata(&db.handle, item.id.clone(), "Example Title").await;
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

    // Actor AND producer on one movie still counts one title.
    let count = count_unique_credits(&pool, person.id, None, None)
        .await
        .expect("count");
    assert_eq!(count, 1);
}

#[tokio::test]
async fn count_unique_credits_zero_when_no_credits() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    let person = test_support::seed_person(&db.handle, "Unknown Person").await;

    let count = count_unique_credits(&pool, person.id, None, None)
        .await
        .expect("count");
    assert_eq!(count, 0);
}

#[tokio::test]
async fn count_people_with_credits_skips_people_without_visible_credits() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/example_title.mkv").await;
    insert_test_metadata(&db.handle, item.id.clone(), "Example Title").await;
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

    let total = count_people_with_credits(&pool, None, None, &[])
        .await
        .expect("count people");
    assert_eq!(total, 1);

    let page =
        find_paginated_by_credit_count(&pool, 0, 10, None, None, PersonSort::CreditsDesc, &[])
            .await
            .expect("page");
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].0.id, keanu.id);
    assert_eq!(page[0].1, 1);
    assert!(
        page.iter().all(|(person, _)| person.id != moss.id),
        "a person with no credit never reaches the page"
    );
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

#[tokio::test]
async fn find_paginated_by_credit_count_honours_each_sort_order() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item_a = insert_test_item(&db.handle, lib.id.clone(), "/movies/order_a.mkv").await;
    let item_b = insert_test_item(&db.handle, lib.id, "/movies/order_b.mkv").await;
    insert_test_metadata(&db.handle, item_a.id.clone(), "Order A").await;
    insert_test_metadata(&db.handle, item_b.id.clone(), "Order B").await;
    let t = now();

    let zoe = test_support::seed_person(&db.handle, "Zoe Saldana").await;
    let al = test_support::seed_person(&db.handle, "Al Pacino").await;
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item_a.id.clone(),
            person_id: zoe.id.clone(),
            character_name: Some("Neytiri".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("zoe credit");
    for (item, character) in [(&item_a, "Michael"), (&item_b, "Michael")] {
        test_support::credit_as_cast(
            &db.handle,
            &NewMediaItemCast {
                media_item_id: item.id.clone(),
                person_id: al.id.clone(),
                character_name: Some(character.to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("al credit");
    }

    let names = |page: Vec<(Person, i64)>| {
        page.into_iter()
            .map(|(person, _)| person.name)
            .collect::<Vec<_>>()
    };

    let credits_desc =
        find_paginated_by_credit_count(&pool, 0, 10, None, None, PersonSort::CreditsDesc, &[])
            .await
            .expect("credits desc");
    assert_eq!(names(credits_desc), vec!["Al Pacino", "Zoe Saldana"]);

    let credits_asc =
        find_paginated_by_credit_count(&pool, 0, 10, None, None, PersonSort::CreditsAsc, &[])
            .await
            .expect("credits asc");
    assert_eq!(names(credits_asc), vec!["Zoe Saldana", "Al Pacino"]);

    let name_desc =
        find_paginated_by_credit_count(&pool, 0, 10, None, None, PersonSort::NameDesc, &[])
            .await
            .expect("name desc");
    assert_eq!(names(name_desc), vec!["Zoe Saldana", "Al Pacino"]);
}

#[tokio::test]
async fn role_filter_narrows_people_to_a_matching_credit() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/movies/roles.mkv").await;
    insert_test_metadata(&db.handle, item.id.clone(), "Roles Movie").await;
    let t = now();

    let actor = test_support::seed_person(&db.handle, "Actor Person").await;
    let director = test_support::seed_person(&db.handle, "Director Person").await;
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: item.id.clone(),
            person_id: actor.id.clone(),
            character_name: Some("Lead".to_owned()),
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
            person_id: director.id.clone(),
            job: "Director".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("crew");

    let actor_roles = vec!["actor".to_owned()];
    let actors =
        find_paginated_by_credit_count(&pool, 0, 10, None, None, PersonSort::NameAsc, &actor_roles)
            .await
            .expect("actors");
    assert_eq!(
        actors
            .iter()
            .map(|(person, _)| person.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Actor Person"]
    );

    let director_roles = vec!["director".to_owned()];
    let directors = find_paginated_by_credit_count(
        &pool,
        0,
        10,
        None,
        None,
        PersonSort::NameAsc,
        &director_roles,
    )
    .await
    .expect("directors");
    assert_eq!(
        directors
            .iter()
            .map(|(person, _)| person.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Director Person"]
    );

    assert_eq!(
        count_people_with_credits(&pool, None, None, &actor_roles)
            .await
            .expect("count"),
        1
    );
}

/// A credit the viewer cannot open must not satisfy the role filter: the only
/// visible credit is crew work, so `roles = ["actor"]` skips this person even
/// though an actor credit exists in an ungranted library.
#[tokio::test]
async fn role_filter_ignores_credits_outside_the_viewers_grants() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let granted =
        test_support::seed_library(&db.handle, "Granted Movies", LibraryType::Movie, "").await;
    let hidden =
        test_support::seed_library(&db.handle, "Hidden Movies", LibraryType::Movie, "").await;
    let visible_item =
        insert_test_item(&db.handle, granted.id.clone(), "/movies/visible.mkv").await;
    insert_test_metadata(&db.handle, visible_item.id.clone(), "Visible Movie").await;
    let hidden_item = insert_test_item(&db.handle, hidden.id.clone(), "/movies/hidden.mkv").await;
    insert_test_metadata(&db.handle, hidden_item.id.clone(), "Hidden Movie").await;
    let t = now();

    let person = test_support::seed_person(&db.handle, "Mixed Credit Person").await;
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: hidden_item.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Lead".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("hidden cast credit");
    test_support::credit_as_crew(
        &db.handle,
        &NewMediaItemCrew {
            media_item_id: visible_item.id.clone(),
            person_id: person.id.clone(),
            job: "Director".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("visible crew credit");

    let allowed = [granted.id.clone()];
    let actor_roles = vec!["actor".to_owned()];
    assert!(
        find_paginated_by_credit_count(
            &pool,
            0,
            10,
            None,
            Some(&allowed),
            PersonSort::NameAsc,
            &actor_roles,
        )
        .await
        .expect("actors")
        .is_empty(),
        "the actor credit lives in an ungranted library and must not match"
    );
    assert_eq!(
        count_people_with_credits(&pool, None, Some(&allowed), &actor_roles)
            .await
            .expect("count"),
        0
    );

    // The visible crew credit still matches its own role, and an unrestricted
    // viewer sees the actor credit — proving the data is there.
    let director_roles = vec!["director".to_owned()];
    assert_eq!(
        find_paginated_by_credit_count(
            &pool,
            0,
            10,
            None,
            Some(&allowed),
            PersonSort::NameAsc,
            &director_roles,
        )
        .await
        .expect("directors")
        .len(),
        1
    );
    assert_eq!(
        find_paginated_by_credit_count(&pool, 0, 10, None, None, PersonSort::NameAsc, &actor_roles)
            .await
            .expect("unrestricted actors")
            .len(),
        1
    );
}

/// "Recently credited" is driven by the newest visible credit, so a newer
/// credit in an ungranted library cannot float a person up the list.
#[tokio::test]
async fn recent_sort_ignores_credits_outside_the_viewers_grants() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let granted =
        test_support::seed_library(&db.handle, "Granted Movies", LibraryType::Movie, "").await;
    let hidden =
        test_support::seed_library(&db.handle, "Hidden Movies", LibraryType::Movie, "").await;
    let granted_item =
        insert_test_item(&db.handle, granted.id.clone(), "/movies/granted.mkv").await;
    insert_test_metadata(&db.handle, granted_item.id.clone(), "Granted Movie").await;
    let hidden_item = insert_test_item(&db.handle, hidden.id.clone(), "/movies/hidden.mkv").await;
    insert_test_metadata(&db.handle, hidden_item.id.clone(), "Hidden Movie").await;

    let ordinary = test_support::seed_person(&db.handle, "Ordinary Person").await;
    let lately_hidden = test_support::seed_person(&db.handle, "Lately Hidden Person").await;
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: granted_item.id.clone(),
            person_id: ordinary.id.clone(),
            character_name: Some("Lead".to_owned()),
            billing_order: Some(1),
            created_at: 100,
        },
    )
    .await
    .expect("ordinary credit");
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: granted_item.id.clone(),
            person_id: lately_hidden.id.clone(),
            character_name: Some("Support".to_owned()),
            billing_order: Some(2),
            created_at: 50,
        },
    )
    .await
    .expect("visible older credit");
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: hidden_item.id.clone(),
            person_id: lately_hidden.id.clone(),
            character_name: Some("Cameo".to_owned()),
            billing_order: Some(3),
            created_at: 9_999,
        },
    )
    .await
    .expect("hidden newer credit");

    let allowed = [granted.id.clone()];
    let scoped = find_paginated_by_credit_count(
        &pool,
        0,
        10,
        None,
        Some(&allowed),
        PersonSort::RecentlyCreditedDesc,
        &[],
    )
    .await
    .expect("scoped recency");
    assert_eq!(
        scoped
            .iter()
            .map(|(person, _)| person.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Ordinary Person", "Lately Hidden Person"],
        "the hidden 9_999 credit must not outrank the visible 100 credit"
    );
}
