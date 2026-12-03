use super::*;

/// `provider_id` and `headshot_url` stay `None`.
pub async fn seed_person(handle: &crate::write_actor::WriteActorHandle, name: &str) -> Person {
    let now = now_secs();
    let id = PersonId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::People,
            vec![
                "id",
                "name",
                "provider_id",
                "headshot_url",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(name),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_person: insert must succeed");
    Person {
        id,
        name: name.to_owned(),
        provider_id: None,
        headshot_url: None,
        created_at: now,
        updated_at: now,
    }
}

/// The stored-column shape: `headshot_url` is set but no `people_images` row
/// exists yet.
pub async fn seed_person_with_headshot(
    handle: &crate::write_actor::WriteActorHandle,
    name: &str,
    headshot_url: &str,
) -> Person {
    let now = now_secs();
    let id = PersonId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::People,
            vec![
                "id",
                "name",
                "provider_id",
                "headshot_url",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(name),
                SqlValue::null(),
                SqlValue::text(headshot_url),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_person_with_headshot: insert must succeed");
    Person {
        id,
        name: name.to_owned(),
        provider_id: None,
        headshot_url: Some(headshot_url.to_owned()),
        created_at: now,
        updated_at: now,
    }
}
