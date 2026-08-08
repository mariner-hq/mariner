use crate::models::error::ModelError;
use sqlx::SqlitePool;
use uuid::Uuid;

use super::*;
use crate::domain::{LibraryId, PersonId};
use crate::models::library::{insert as insert_lib, Library, LibraryType, NewLibrary};
use crate::models::media_item::{self, NewMediaItem};
use crate::test_support::{now_secs, test_pool};

fn now() -> i64 {
    now_secs()
}

async fn insert_test_library(pool: &SqlitePool) -> Library {
    let t = now();
    insert_lib(
        pool,
        &NewLibrary {
            name: format!("test_lib_person_{}", t),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library")
}

async fn insert_test_item(
    pool: &SqlitePool,
    library_id: LibraryId,
    path: &str,
) -> media_item::MediaItem {
    let t = now();
    media_item::insert(
        pool,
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

// -------------------------------------------------------------------
// Person CRUD
// -------------------------------------------------------------------

#[tokio::test]
async fn insert_and_find_person() {
    let pool = test_pool().await;
    let t = now();

    let person = insert(
        &pool,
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
    let pool = test_pool().await;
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
    let pool = test_pool().await;
    let t = now();

    insert(
        &pool,
        &NewPerson {
            name: "Zoe Saldana".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert zoe");

    insert(
        &pool,
        &NewPerson {
            name: "Al Pacino".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert al");

    let all = find_all(&pool).await.expect("find all");
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].name, "Al Pacino");
    assert_eq!(all[1].name, "Zoe Saldana");
}

#[tokio::test]
async fn find_by_name_returns_person_when_found() {
    let pool = test_pool().await;
    let t = now();

    insert(
        &pool,
        &NewPerson {
            name: "Scarlett Johansson".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    let found = find_by_name(&pool, "Scarlett Johansson")
        .await
        .expect("find by name");
    assert!(found.is_some());
    assert_eq!(found.unwrap().name, "Scarlett Johansson");
}

#[tokio::test]
async fn find_by_name_returns_none_when_not_found() {
    let pool = test_pool().await;
    let found = find_by_name(&pool, "No Such Person")
        .await
        .expect("find by name");
    assert!(found.is_none());
}

#[tokio::test]
async fn delete_person_succeeds() {
    let pool = test_pool().await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Temp Person".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    delete(&pool, person.id.clone()).await.expect("delete");
    let result = find_by_id(&pool, person.id).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn delete_nonexistent_person_is_noop() {
    let pool = test_pool().await;
    delete(&pool, PersonId::new())
        .await
        .expect("delete nonexistent");
}

// -------------------------------------------------------------------
// Cast credit operations
// -------------------------------------------------------------------

#[tokio::test]
async fn credit_person_as_cast_with_character() {
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert person");

    let cast = credit_as_cast(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/unknown.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Extra Actor".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert person");

    credit_as_cast(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person1 = insert(
        &pool,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert p1");

    let person2 = insert(
        &pool,
        &NewPerson {
            name: "Carrie-Anne Moss".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert p2");

    // Insert out of billing order.
    credit_as_cast(
        &pool,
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

    credit_as_cast(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/nutty_professor.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Eddie Murphy".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    credit_as_cast(
        &pool,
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

    credit_as_cast(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    credit_as_cast(
        &pool,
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

    let result = credit_as_cast(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    let result = credit_as_cast(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person1 = insert(
        &pool,
        &NewPerson {
            name: "Extra Actor".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert extra");

    let person2 = insert(
        &pool,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert keanu");

    // Extra with no billing order (NULL).
    credit_as_cast(
        &pool,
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

    // Keanu with billing_order 1.
    credit_as_cast(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    credit_as_cast(
        &pool,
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

    let removed = uncredit_cast(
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;

    let removed = uncredit_cast(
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/unknown.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Extra".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    credit_as_cast(
        &pool,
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

    let removed = uncredit_cast(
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/unknown.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Extra".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    // Insert two NULL-character credits (both succeed due to SQLite NULL behavior).
    credit_as_cast(
        &pool,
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

    credit_as_cast(
        &pool,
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
    let removed = uncredit_cast(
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

// -------------------------------------------------------------------
// Crew credit operations
// -------------------------------------------------------------------

#[tokio::test]
async fn credit_person_as_crew_with_job() {
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Christopher Nolan".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert person");

    let crew = credit_as_crew(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Christopher Nolan".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    credit_as_crew(
        &pool,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Director".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("director");

    credit_as_crew(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Christopher Nolan".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    credit_as_crew(
        &pool,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Director".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("first credit");

    let result = credit_as_crew(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Christopher Nolan".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    credit_as_crew(
        &pool,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Director".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("credit");

    let removed = uncredit_crew(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;

    let removed = uncredit_crew(
        &pool,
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

// -------------------------------------------------------------------
// Cascade / batch operations
// -------------------------------------------------------------------

#[tokio::test]
async fn deleting_media_item_removes_cast_credits_but_not_person() {
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert person");

    credit_as_cast(
        &pool,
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

    // Delete the media item.
    media_item::delete(&pool, item.id.clone())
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert person");

    credit_as_cast(
        &pool,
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

    credit_as_crew(
        &pool,
        &NewMediaItemCrew {
            media_item_id: item.id.clone(),
            person_id: person.id.clone(),
            job: "Stunt Coordinator".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("crew");

    delete(&pool, person.id).await.expect("delete person");

    // Item should still exist.
    let found_item = media_item::find_by_id(&pool, item.id.clone()).await;
    assert!(found_item.is_ok());

    // Cast should be gone.
    let cast = find_cast_for_item(&pool, item.id).await.expect("find cast");
    assert!(cast.is_empty());
}

#[tokio::test]
async fn batch_fetch_cast_for_multiple_items() {
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item1 = insert_test_item(&pool, lib.id.clone(), "/movies/example_title.mkv").await;
    let item2 = insert_test_item(&pool, lib.id, "/movies/john_wick.mkv").await;
    let t = now();

    let keanu = insert(
        &pool,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert keanu");

    credit_as_cast(
        &pool,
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

    credit_as_cast(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    credit_as_cast(
        &pool,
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

    credit_as_crew(
        &pool,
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
    let pool = test_pool().await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Unknown Person".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    let count = count_credits_by_person(&pool, person.id)
        .await
        .expect("count");
    assert_eq!(count, 0);
}

#[tokio::test]
async fn count_credits_by_people_batch_works() {
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let keanu = insert(
        &pool,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert keanu");

    let moss = insert(
        &pool,
        &NewPerson {
            name: "Carrie-Anne Moss".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert moss");

    credit_as_cast(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/movies/example_title.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Keanu Reeves".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    // Same person is both cast and crew on the same item.
    credit_as_cast(
        &pool,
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

    credit_as_crew(
        &pool,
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
    let pool = test_pool().await;
    let lib = insert_test_library(&pool).await;
    let allowed = insert_test_item(&pool, lib.id.clone(), "/movies/good.mkv").await;
    let restricted = insert_test_item(&pool, lib.id, "/movies/scary.mkv").await;
    let t = now();

    let person = insert(
        &pool,
        &NewPerson {
            name: "Dual Role".to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert");

    for item_id in [allowed.id, restricted.id.clone()] {
        credit_as_cast(
            &pool,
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
    crate::models::media_metadata::insert(
        &pool,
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

// ---------------------------------------------------------------------------
// Batch operations (MAR-024 post-task efficiency)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn find_by_names_returns_existing_persons() {
    let pool = test_pool().await;
    let t = now();

    let _p1 = insert(
        &pool,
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

    let _p2 = insert(
        &pool,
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

    // Verify bob's optional fields round-trip.
    let bob = found.iter().find(|p| p.name == "bob").unwrap();
    assert_eq!(bob.provider_id.as_deref(), Some("bob-1"));
    assert_eq!(bob.headshot_url.as_deref(), Some("bob.jpg"));
}

#[tokio::test]
async fn find_by_names_empty_input_returns_empty() {
    let pool = test_pool().await;
    let found = find_by_names(&pool, &[]).await.expect("empty lookup");
    assert!(found.is_empty());
}

#[tokio::test]
async fn insert_batch_creates_multiple_persons() {
    let pool = test_pool().await;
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

    let inserted = insert_batch(&pool, &persons).await.expect("batch insert");
    assert_eq!(inserted.len(), 2);

    let found = find_by_names(&pool, &["dave".into(), "eve".into()])
        .await
        .expect("verify");
    assert_eq!(found.len(), 2);
}

#[tokio::test]
async fn insert_batch_empty_input_returns_empty() {
    let pool = test_pool().await;
    let inserted = insert_batch(&pool, &[]).await.expect("empty batch");
    assert!(inserted.is_empty());
}

#[tokio::test]
async fn cast_and_crew_batch_credits_work() {
    let pool = test_pool().await;
    let t = now();

    let lib = insert_test_library(&pool).await;
    let item = insert_test_item(&pool, lib.id, "/test/batch_credit.mkv").await;

    // Insert persons first.
    let person = insert(
        &pool,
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

    // Batch cast credit.
    let cast_credits = vec![NewMediaItemCast {
        media_item_id: item.id.clone(),
        person_id: person.id.clone(),
        character_name: Some("Hero".into()),
        billing_order: Some(0),
        created_at: t,
    }];
    credit_as_cast_batch(&pool, &cast_credits)
        .await
        .expect("batch cast");

    // Batch crew credit.
    let crew_credits = vec![NewMediaItemCrew {
        media_item_id: item.id.clone(),
        person_id: person.id.clone(),
        job: "Director".into(),
        created_at: t,
    }];
    credit_as_crew_batch(&pool, &crew_credits)
        .await
        .expect("batch crew");

    // Verify cast.
    let cast = find_cast_for_item(&pool, item.id.clone())
        .await
        .expect("find cast");
    assert_eq!(cast.len(), 1);
    assert_eq!(cast[0].character_name.as_deref(), Some("Hero"));

    // Verify crew.
    let crew = find_crew_for_item(&pool, item.id).await.expect("find crew");
    assert_eq!(crew.len(), 1);
    assert_eq!(crew[0].job, "Director");
}

#[tokio::test]
async fn cast_batch_empty_input_is_noop() {
    let pool = test_pool().await;
    credit_as_cast_batch(&pool, &[])
        .await
        .expect("empty cast batch");
}

#[tokio::test]
async fn crew_batch_empty_input_is_noop() {
    let pool = test_pool().await;
    credit_as_crew_batch(&pool, &[])
        .await
        .expect("empty crew batch");
}
