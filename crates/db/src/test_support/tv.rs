use super::*;

/// Seed a TV show linked to a library with sensible defaults.
///
/// `provider_id` and `provider` default to `None`; `content_rating` is
/// `None` unless given (used by parental-control tests to seed a restricted
/// show).
pub async fn seed_tv_show(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: &LibraryId,
    title: &str,
    content_rating: Option<&str>,
) -> TvShow {
    let now = now_secs();
    let id = ShowId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::TvShows,
            vec![
                "id",
                "library_id",
                "title",
                "provider_id",
                "provider",
                "poster_url",
                "overview",
                "year",
                "content_rating",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(library_id.to_string()),
                SqlValue::text(title),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                content_rating
                    .map(SqlValue::text)
                    .unwrap_or(SqlValue::null()),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_tv_show: insert must succeed");
    TvShow {
        id,
        library_id: library_id.clone(),
        title: title.to_owned(),
        provider_id: None,
        provider: None,
        poster_url: None,
        backdrop_url: None,
        overview: None,
        year: None,
        content_rating: content_rating.map(str::to_owned),
        status: None,
        original_language: None,
        original_country: None,
        original_network: None,
        first_aired: None,
        last_aired: None,
        next_aired: None,
        average_runtime: None,
        score: None,
        mariner_score: None,
        mariner_popularity: None,
        created_at: now,
        updated_at: now,
    }
}

/// Seed a TV show carrying real provider metadata, so it passes the presentability rule
/// presentability predicate without needing any enriched episodes.
pub async fn seed_enriched_tv_show(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: &LibraryId,
    title: &str,
    content_rating: Option<&str>,
) -> TvShow {
    let mut show = seed_tv_show(handle, library_id, title, content_rating).await;
    handle
        .update(
            WritePriority::Low,
            TableName::TvShows,
            vec!["provider_id", "provider"],
            vec![
                SqlValue::text(format!("test-{}", title)),
                SqlValue::text("test"),
            ],
            vec!["id"],
            vec![SqlValue::text(show.id.to_string())],
        )
        .await
        .expect("seed_enriched_tv_show: update must succeed");
    show.provider_id = Some(format!("test-{title}"));
    show.provider = Some("test".to_owned());
    show
}

/// Seed a TV season belonging to a show with sensible defaults.
///
/// `provider_id` defaults to `None`.
pub async fn seed_tv_season(
    handle: &crate::write_actor::WriteActorHandle,
    show_id: &ShowId,
    season_number: i64,
) -> TvSeason {
    let now = now_secs();
    let id = SeasonId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::TvSeasons,
            vec![
                "id",
                "show_id",
                "season_number",
                "provider_id",
                "poster_url",
                "overview",
                "name",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(show_id.to_string()),
                SqlValue::integer(season_number),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_tv_season: insert must succeed");
    TvSeason {
        id,
        show_id: show_id.clone(),
        season_number,
        provider_id: None,
        poster_url: None,
        backdrop_url: None,
        overview: None,
        name: None,
        year: None,
        air_date: None,
        created_at: now,
        updated_at: now,
    }
}
