use super::model::{NewWebhookConfig, WebhookConfig};
use super::repo;
use crate::test_support;
use crate::{UserId, WebhookConfigId};

async fn seed_user(pool: &sqlx::SqlitePool) -> UserId {
    let user_id = UserId::new();
    sqlx::query(
        "INSERT INTO users (id, username, password_hash, is_admin, created_at, updated_at)
         VALUES (?1, 'admin', 'hash', 1, 1000, 1000)",
    )
    .bind(&user_id)
    .execute(pool)
    .await
    .unwrap();
    user_id
}

fn config(user_id: &UserId, url: &str, event_types: &[&str]) -> NewWebhookConfig {
    NewWebhookConfig::from_event_types(
        WebhookConfigId::new(),
        url.to_owned(),
        event_types.iter().map(|s| s.to_string()).collect(),
        user_id.clone(),
        1000,
    )
}

#[tokio::test]
async fn insert_and_find_by_id() {
    let pool = test_support::test_pool().await;
    let user_id = seed_user(&pool).await;

    let inserted = repo::insert(
        &pool,
        &config(&user_id, "https://example.com/hook", &["library.scanned"]),
    )
    .await
    .unwrap();
    assert!(inserted.enabled, "new configs start enabled");

    let found = repo::find_by_id(&pool, inserted.id.clone()).await.unwrap();
    assert_eq!(found.id, inserted.id);
    assert_eq!(found.url, "https://example.com/hook");
    assert_eq!(found.parsed_event_types(), vec!["library.scanned"]);
    assert_eq!(found.created_by, user_id);
}

#[tokio::test]
async fn find_by_id_missing_returns_webhook_config_not_found() {
    let pool = test_support::test_pool().await;
    let err = repo::find_by_id(&pool, WebhookConfigId::new())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        crate::models::ModelError::WebhookConfigNotFound(_)
    ));
}

#[tokio::test]
async fn find_enabled_for_event_matches_subscribed_configs() {
    let pool = test_support::test_pool().await;
    let user_id = seed_user(&pool).await;

    repo::insert(
        &pool,
        &config(&user_id, "https://example.com/a", &["library.scanned"]),
    )
    .await
    .unwrap();
    repo::insert(
        &pool,
        &config(&user_id, "https://example.com/b", &["stream.started"]),
    )
    .await
    .unwrap();
    repo::insert(
        &pool,
        &config(
            &user_id,
            "https://example.com/c",
            &["library.scanned", "stream.started"],
        ),
    )
    .await
    .unwrap();

    let for_scan = repo::find_enabled_for_event(&pool, "library.scanned")
        .await
        .unwrap();
    let urls: Vec<&str> = for_scan.iter().map(|c| c.url.as_str()).collect();
    assert_eq!(urls, vec!["https://example.com/a", "https://example.com/c"]);

    let for_unknown = repo::find_enabled_for_event(&pool, "no.such.event")
        .await
        .unwrap();
    assert!(for_unknown.is_empty());
}

#[tokio::test]
async fn delete_by_id_removes_row_and_reports_whether_it_existed() {
    let pool = test_support::test_pool().await;
    let user_id = seed_user(&pool).await;

    let inserted = repo::insert(
        &pool,
        &config(&user_id, "https://example.com/a", &["stream.started"]),
    )
    .await
    .unwrap();

    let deleted = repo::delete_by_id(&pool, inserted.id.clone())
        .await
        .unwrap();
    assert!(deleted, "row existed");
    let again = repo::delete_by_id(&pool, inserted.id).await.unwrap();
    assert!(!again, "row already gone");
}

#[tokio::test]
async fn parsed_event_types_round_trips() {
    let user_id = UserId::new();
    let raw = NewWebhookConfig::from_event_types(
        WebhookConfigId::new(),
        "https://example.com".to_owned(),
        vec!["a".to_owned(), "b".to_owned()],
        user_id,
        1000,
    );
    let row = WebhookConfig {
        id: raw.id.clone(),
        url: raw.url.clone(),
        event_types: raw.event_types.clone(),
        created_by: raw.created_by.clone(),
        created_at: raw.created_at,
        enabled: true,
    };
    assert_eq!(row.parsed_event_types(), vec!["a", "b"]);
}
