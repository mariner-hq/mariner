use super::*;

/// Optional provider fields for [`seed_media_metadata_with`].
#[derive(Debug, Clone, Default)]
pub struct SeedMediaMetadata {
    pub provider: Option<String>,
    pub provider_id: Option<String>,
    pub content_rating: Option<String>,
    pub needs_review: bool,
}

/// Seed media metadata for an item with sensible defaults.
///
/// All provider-sourced optional fields default to `None`; `needs_review`
/// defaults to `false`.
pub async fn seed_media_metadata(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    title: &str,
) -> MediaMetadata {
    seed_media_metadata_with(handle, item_id, title, SeedMediaMetadata::default()).await
}

/// Seed a media metadata row with optional provider identity / rating /
/// needs-review flags. Tests use this instead of spelling out the
/// `NewMediaMetadata` builder (factory convention).
pub async fn seed_media_metadata_with(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    title: &str,
    extra: SeedMediaMetadata,
) -> MediaMetadata {
    let now = now_secs();
    let id = MediaMetadataId::new();
    let opt_text = |value: &Option<String>| match value {
        Some(v) => SqlValue::text(v),
        None => SqlValue::null(),
    };
    handle
        .upsert(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec![
                "id",
                "media_item_id",
                "title",
                "year",
                "runtime",
                "overview",
                "poster_url",
                "backdrop_url",
                "provider_id",
                "provider",
                "release_date",
                "vote_average",
                "vote_count",
                "content_rating",
                "needs_review",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(item_id.to_string()),
                SqlValue::text(title),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                opt_text(&extra.provider_id),
                opt_text(&extra.provider),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                opt_text(&extra.content_rating),
                SqlValue::integer(i64::from(extra.needs_review)),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            vec!["media_item_id"],
            vec![
                "title",
                "year",
                "runtime",
                "overview",
                "poster_url",
                "backdrop_url",
                "provider_id",
                "provider",
                "release_date",
                "vote_average",
                "vote_count",
                "content_rating",
                "needs_review",
                "updated_at",
            ],
        )
        .await
        .expect("seed_media_metadata: upsert must succeed");
    MediaMetadata {
        id,
        media_item_id: item_id.clone(),
        title: title.to_owned(),
        year: None,
        runtime: None,
        overview: None,
        poster_url: None,
        backdrop_url: None,
        provider_id: extra.provider_id,
        provider: extra.provider,
        release_date: None,
        vote_average: None,
        vote_count: None,
        content_rating: extra.content_rating,
        needs_review: extra.needs_review,
        tagline: None,
        status: None,
        original_language: None,
        original_country: None,
        budget: None,
        revenue: None,
        mariner_score: None,
        mariner_popularity: None,
        created_at: now,
        updated_at: now,
    }
}

/// Seed a metadata override for an item.
pub async fn seed_metadata_override(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    field_name: &str,
    override_value: &str,
) -> MetadataOverride {
    let now = now_secs();
    metadata_override::insert(
        handle,
        &NewMetadataOverride {
            media_item_id: item_id.clone(),
            field_name: field_name.to_owned(),
            override_value: override_value.to_owned(),
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_metadata_override: insert must succeed")
}

/// Seed a provider score row through the WriteActor (test factory).
pub async fn seed_provider_score(
    handle: &crate::write_actor::WriteActorHandle,
    score: &crate::models::provider_score::NewProviderScore,
) {
    let now = now_secs();
    handle
        .upsert(
            WritePriority::Low,
            TableName::ProviderScores,
            vec![
                "id",
                "entity_type",
                "entity_id",
                "provider",
                "metric",
                "value",
                "scale_min",
                "scale_max",
                "sample_size",
                "normalized",
                "updated_at",
            ],
            vec![
                SqlValue::text(crate::ProviderScoreRowId::new().to_string()),
                SqlValue::text(score.entity.as_str()),
                SqlValue::text(score.entity_id.clone()),
                SqlValue::text(score.provider.to_ascii_lowercase()),
                SqlValue::text(score.metric.as_str()),
                SqlValue::real(score.value),
                SqlValue::real(score.scale_min),
                SqlValue::real(score.scale_max),
                SqlValue::opt_integer(score.sample_size),
                SqlValue::real(score.normalized()),
                SqlValue::integer(now),
            ],
            vec!["entity_type", "entity_id", "provider", "metric"],
            vec![
                "value",
                "scale_min",
                "scale_max",
                "sample_size",
                "normalized",
                "updated_at",
            ],
        )
        .await
        .expect("seed_provider_score: upsert must succeed");
}
