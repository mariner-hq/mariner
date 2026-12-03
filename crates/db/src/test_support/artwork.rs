use super::*;

/// Insert a `people_images` headshot row, idempotent on
/// `(person_id, kind, url)`; returns the row's id.
pub async fn seed_person_image(
    handle: &crate::write_actor::WriteActorHandle,
    person_id: &PersonId,
    url: &str,
) -> String {
    let now = now_secs();
    let id = ImageId::new();
    handle
        .upsert(
            WritePriority::Low,
            TableName::PeopleImages,
            vec![
                "id",
                "person_id",
                "kind",
                "provider",
                "url",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(person_id.to_string()),
                SqlValue::text("headshot"),
                SqlValue::text("tmdb"),
                SqlValue::text(url),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            vec!["person_id", "kind", "url"],
            vec!["updated_at"],
        )
        .await
        .expect("seed_person_image: upsert must succeed");
    id.to_string()
}

/// Insert a `media_item_images` row, idempotent on `(media_item_id, kind, url)`.
pub async fn seed_item_image(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    kind: &str,
    url: &str,
) -> String {
    let now = now_secs();
    let id = ImageId::new();
    handle
        .upsert(
            WritePriority::Low,
            TableName::MediaItemImages,
            vec![
                "id",
                "media_item_id",
                "kind",
                "provider",
                "url",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(item_id.to_string()),
                SqlValue::text(kind),
                SqlValue::text("tmdb"),
                SqlValue::text(url),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            vec!["media_item_id", "kind", "url"],
            vec!["updated_at"],
        )
        .await
        .expect("seed_item_image: upsert must succeed");
    id.to_string()
}

/// With an explicit score, so tests can choose the best-of-kind row regardless of
/// insertion order.
pub async fn seed_item_image_scored(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    kind: &str,
    url: &str,
    score: f64,
) -> String {
    let now = now_secs();
    let id = ImageId::new();
    handle
        .upsert(
            WritePriority::Low,
            TableName::MediaItemImages,
            vec![
                "id",
                "media_item_id",
                "kind",
                "provider",
                "url",
                "score",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(item_id.to_string()),
                SqlValue::text(kind),
                SqlValue::text("tmdb"),
                SqlValue::text(url),
                SqlValue::real(score),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            vec!["media_item_id", "kind", "url"],
            vec!["updated_at"],
        )
        .await
        .expect("seed_item_image_scored: upsert must succeed");
    id.to_string()
}
