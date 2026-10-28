use super::*;
use crate::models::error::ModelError;
use crate::models::user;
use crate::test_support;
use crate::{ItemId, UserId};

async fn seeded_user(handle: &crate::write_actor::WriteActorHandle, name: &str) -> UserId {
    test_support::seed_user(handle, name, false).await.id
}

fn provider_request(requested_by: &UserId, title: &str) -> NewMediaRequest {
    let now = test_support::now_secs();
    NewMediaRequest {
        requested_by: requested_by.clone(),
        source: RequestSource::Provider,
        provider: Some("tmdb".into()),
        provider_id: Some("tmdb-movie-27205".into()),
        media_type: Some(RequestMediaType::Movie),
        title: title.to_owned(),
        description: None,
        overview: Some("A thief who steals corporate secrets…".into()),
        year: Some(2010),
        poster_url: Some("https://image.example/inception.jpg".into()),
        runtime_minutes: Some(148),
        release_date: Some("2010-07-16".into()),
        content_rating: Some("PG-13".into()),
        vote_average: Some(8.8),
        vote_count: Some(2_500_000),
        note: Some("please".into()),
        created_at: now,
        updated_at: now,
    }
}

fn manual_request(requested_by: &UserId, title: &str) -> NewMediaRequest {
    let now = test_support::now_secs();
    NewMediaRequest {
        requested_by: requested_by.clone(),
        source: RequestSource::Manual,
        provider: None,
        provider_id: None,
        media_type: None,
        title: title.to_owned(),
        description: Some("1999 director's cut".into()),
        overview: None,
        year: None,
        poster_url: None,
        runtime_minutes: None,
        release_date: None,
        content_rating: None,
        vote_average: None,
        vote_count: None,
        note: None,
        created_at: now,
        updated_at: now,
    }
}

#[tokio::test]
async fn provider_request_round_trips_every_snapshot_field() {
    let db = test_support::test_db().await;
    let user = seeded_user(&db.handle, "viewer").await;
    let inserted = insert(&db.handle, &provider_request(&user, "Inception"))
        .await
        .expect("insert");

    let found = find_by_id(&db.pool, inserted.id.clone())
        .await
        .expect("find");
    assert_eq!(found, inserted);
    assert_eq!(found.source, RequestSource::Provider);
    assert_eq!(found.media_type, Some(RequestMediaType::Movie));
    assert_eq!(found.status, RequestStatus::Pending);
    assert_eq!(found.year, Some(2010));
    assert_eq!(found.vote_average, Some(8.8));
}

#[tokio::test]
async fn manual_request_has_no_provider_fields() {
    let db = test_support::test_db().await;
    let user = seeded_user(&db.handle, "viewer").await;
    let inserted = insert(&db.handle, &manual_request(&user, "A rare film"))
        .await
        .expect("insert");

    let found = find_by_id(&db.pool, inserted.id).await.expect("find");
    assert_eq!(found.source, RequestSource::Manual);
    assert_eq!(found.provider, None);
    assert_eq!(found.provider_id, None);
    assert_eq!(found.media_type, None);
    assert_eq!(found.description.as_deref(), Some("1999 director's cut"));
}

#[tokio::test]
async fn list_by_requester_is_scoped_and_counts() {
    let db = test_support::test_db().await;
    let alice = seeded_user(&db.handle, "alice").await;
    let bob = seeded_user(&db.handle, "bob").await;
    insert(&db.handle, &manual_request(&alice, "Alice one"))
        .await
        .unwrap();
    insert(&db.handle, &manual_request(&alice, "Alice two"))
        .await
        .unwrap();
    insert(&db.handle, &manual_request(&bob, "Bob one"))
        .await
        .unwrap();

    let items = list_by_requester(&db.pool, alice.clone(), 0, 20)
        .await
        .expect("list");
    assert_eq!(items.len(), 2);
    assert_eq!(
        count_by_requester(&db.pool, alice.clone()).await.unwrap(),
        2
    );
    assert!(items.iter().all(|row| row.requested_by == alice));
}

#[tokio::test]
async fn duplicate_pending_requests_are_allowed() {
    let db = test_support::test_db().await;
    let user = seeded_user(&db.handle, "viewer").await;
    insert(&db.handle, &provider_request(&user, "Same title"))
        .await
        .unwrap();
    insert(&db.handle, &provider_request(&user, "Same title"))
        .await
        .unwrap();

    assert_eq!(count_by_requester(&db.pool, user.clone()).await.unwrap(), 2);
    assert_eq!(
        list_by_requester(&db.pool, user, 0, 20)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn resolve_moves_to_a_terminal_state_once() {
    let db = test_support::test_db().await;
    let viewer = seeded_user(&db.handle, "viewer").await;
    let admin = seeded_user(&db.handle, "admin").await;
    let request = insert(&db.handle, &manual_request(&viewer, "Resolve me"))
        .await
        .unwrap();

    let resolved = resolve(
        &db.pool,
        &db.handle,
        request.id.clone(),
        RequestStatus::Added,
        admin.clone(),
        test_support::now_secs(),
    )
    .await
    .expect("resolve");
    assert_eq!(resolved.status, RequestStatus::Added);
    assert_eq!(resolved.resolved_by, Some(admin));
    assert!(resolved.resolved_at.is_some());
    assert_eq!(count_pending(&db.pool).await.unwrap(), 0);

    let err = resolve(
        &db.pool,
        &db.handle,
        request.id,
        RequestStatus::Declined,
        seeded_user(&db.handle, "other-admin").await,
        test_support::now_secs(),
    )
    .await
    .expect_err("already resolved");
    assert!(matches!(err, ModelError::MediaRequestNotPending(_)));
}

#[tokio::test]
async fn delete_pending_only_removes_a_waiting_request() {
    let db = test_support::test_db().await;
    let viewer = seeded_user(&db.handle, "viewer").await;
    let admin = seeded_user(&db.handle, "admin").await;
    let request = insert(&db.handle, &manual_request(&viewer, "Withdraw me"))
        .await
        .unwrap();

    assert_eq!(
        delete_pending(&db.handle, request.id.clone())
            .await
            .unwrap(),
        1
    );
    assert!(matches!(
        find_by_id(&db.pool, request.id.clone()).await,
        Err(ModelError::MediaRequestNotFound(_))
    ));
    assert_eq!(delete_pending(&db.handle, request.id).await.unwrap(), 0);

    let other = insert(&db.handle, &manual_request(&viewer, "Already done"))
        .await
        .unwrap();
    resolve(
        &db.pool,
        &db.handle,
        other.id.clone(),
        RequestStatus::Exists,
        admin,
        test_support::now_secs(),
    )
    .await
    .unwrap();
    assert_eq!(delete_pending(&db.handle, other.id).await.unwrap(), 0);
}

#[tokio::test]
async fn admin_list_links_a_provider_request_to_an_existing_entity() {
    let db = test_support::test_db().await;
    let viewer = seeded_user(&db.handle, "viewer").await;
    let request = insert(&db.handle, &provider_request(&viewer, "Inception"))
        .await
        .unwrap();
    let item_id = ItemId::new().to_string();
    test_support::seed_provider_id(
        &db.handle,
        crate::models::ProviderIdEntity::Movie,
        &item_id,
        "tmdb",
        "tmdb-movie-27205",
    )
    .await;

    let rows = list_admin(&db.pool, None, 0, 20).await.expect("admin list");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].requester_username, "viewer");
    assert_eq!(rows[0].request.id, request.id);
    assert_eq!(
        rows[0].existing_entity_id.as_deref(),
        Some(item_id.as_str())
    );

    let manual = insert(&db.handle, &manual_request(&viewer, "Manual"))
        .await
        .unwrap();
    let manual_rows = list_admin(&db.pool, Some(RequestStatus::Pending), 0, 20)
        .await
        .expect("manual list");
    let manual_row = manual_rows
        .iter()
        .find(|row| row.request.id == manual.id)
        .expect("manual row");
    assert_eq!(manual_row.existing_entity_id, None);
}

#[tokio::test]
async fn deleting_a_user_cascades_their_requests() {
    let db = test_support::test_db().await;
    let viewer = seeded_user(&db.handle, "viewer").await;
    let request = insert(&db.handle, &manual_request(&viewer, "Delete me"))
        .await
        .unwrap();
    user::delete(&db.handle, viewer).await.expect("delete user");
    assert!(matches!(
        find_by_id(&db.pool, request.id).await,
        Err(ModelError::MediaRequestNotFound(_))
    ));
}
