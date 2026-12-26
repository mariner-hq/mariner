use super::*;

/// Disposable scale fixture for measuring the authenticated related-movie
/// route. The import is deliberately outside the measured request.
pub async fn seed_dense_movie_affinity(db: &TestDb) {
    sqlx::raw_sql(concat!(
        include_str!("fixtures/movie_affinity.sql"),
        include_str!("fixtures/movie_affinity_restricted.sql"),
        include_str!("fixtures/movie_affinity_dense.sql"),
    ))
    .execute(&db.pool)
    .await
    .expect("dense movie affinity fixture");
}

pub async fn seed_genre(handle: &crate::write_actor::WriteActorHandle, name: &str) -> Genre {
    let now = now_secs();
    let id = GenreId::new();
    let resolved = mariner_types::resolve_genre(None, name);
    let key = resolved.key;
    let name = resolved.name;
    handle
        .insert(
            WritePriority::Low,
            TableName::Genres,
            vec!["id", "key", "name", "created_at", "updated_at"],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(key.clone()),
                SqlValue::text(&name),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_genre: insert must succeed");
    Genre {
        id,
        key,
        name,
        created_at: now,
        updated_at: now,
    }
}

pub async fn seed_company(handle: &crate::write_actor::WriteActorHandle, name: &str) -> Company {
    let now = now_secs();
    let id = CompanyId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::Companies,
            vec![
                "id",
                "name",
                "provider_id",
                "slug",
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
        .expect("seed_company: insert must succeed");
    Company {
        id,
        name: name.to_owned(),
        provider_id: None,
        slug: None,
        created_at: now,
        updated_at: now,
    }
}

pub async fn seed_media_item_company(
    handle: &crate::write_actor::WriteActorHandle,
    media_item_id: &ItemId,
    company_id: &CompanyId,
) -> MediaItemCompanyId {
    let now = now_secs();
    let id = MediaItemCompanyId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::MediaItemCompanies,
            vec!["id", "media_item_id", "company_id", "created_at"],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(media_item_id.to_string()),
                SqlValue::text(company_id.to_string()),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_media_item_company: insert must succeed");
    id
}
