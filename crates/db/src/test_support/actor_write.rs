use super::*;

// ---------------------------------------------------------------------------
// Actor-backed write helpers (test-only equivalents of removed repo writers)
// ---------------------------------------------------------------------------

pub async fn insert_media_metadata(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewMediaMetadata,
) -> Result<MediaMetadata, ModelError> {
    let id = MediaMetadataId::new();
    let vote_average = match new.vote_average() {
        Some(v) => SqlValue::real(v),
        None => SqlValue::null(),
    };
    handle
        .insert(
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
                SqlValue::text(new.media_item_id().to_string()),
                SqlValue::text(new.title()),
                SqlValue::opt_integer(new.year()),
                SqlValue::opt_integer(new.runtime()),
                SqlValue::opt_text(new.overview()),
                SqlValue::opt_text(new.poster_url()),
                SqlValue::opt_text(new.backdrop_url()),
                SqlValue::opt_text(new.provider_id()),
                SqlValue::opt_text(new.provider()),
                SqlValue::opt_text(new.release_date()),
                vote_average,
                SqlValue::opt_integer(new.vote_count()),
                SqlValue::opt_text(new.content_rating()),
                SqlValue::integer(if new.needs_review() { 1 } else { 0 }),
                SqlValue::integer(new.created_at()),
                SqlValue::integer(new.updated_at()),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(MediaMetadata {
        id,
        media_item_id: new.media_item_id(),
        title: new.title().to_owned(),
        year: new.year(),
        runtime: new.runtime(),
        overview: new.overview().map(str::to_owned),
        poster_url: new.poster_url().map(str::to_owned),
        backdrop_url: new.backdrop_url().map(str::to_owned),
        provider_id: new.provider_id().map(str::to_owned),
        provider: new.provider().map(str::to_owned),
        release_date: new.release_date().map(str::to_owned),
        vote_average: new.vote_average(),
        vote_count: new.vote_count(),
        content_rating: new.content_rating().map(str::to_owned),
        needs_review: new.needs_review(),
        tagline: None,
        status: None,
        original_language: None,
        original_country: None,
        budget: None,
        revenue: None,
        mariner_score: None,
        mariner_popularity: None,
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

pub async fn update_media_metadata(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    fields: &UpdateMediaMetadata,
) -> Result<MediaMetadata, ModelError> {
    let now = now_secs();
    let vote_average = match fields.vote_average {
        Some(v) => SqlValue::real(v),
        None => SqlValue::null(),
    };
    handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec![
                "title",
                "year",
                "runtime",
                "overview",
                "poster_url",
                "provider_id",
                "provider",
                "release_date",
                "vote_average",
                "vote_count",
                "content_rating",
                "needs_review",
                "updated_at",
            ],
            vec![
                SqlValue::text(&fields.title),
                SqlValue::opt_integer(fields.year),
                SqlValue::opt_integer(fields.runtime),
                SqlValue::opt_text(fields.overview.as_deref()),
                SqlValue::opt_text(fields.poster_url.as_deref()),
                SqlValue::opt_text(fields.provider_id.as_deref()),
                SqlValue::opt_text(fields.provider.as_deref()),
                SqlValue::opt_text(fields.release_date.as_deref()),
                vote_average,
                SqlValue::opt_integer(fields.vote_count),
                SqlValue::opt_text(fields.content_rating.as_deref()),
                SqlValue::integer(if fields.needs_review { 1 } else { 0 }),
                SqlValue::integer(now),
            ],
            vec!["media_item_id"],
            vec![SqlValue::text(fields.media_item_id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    media_metadata::find_by_media_item_id(pool, fields.media_item_id.clone()).await
}

pub async fn upsert_media_metadata(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    params: UpsertMetadata<'_>,
) -> Result<MediaMetadata, ModelError> {
    let now = now_secs();
    let id = MediaMetadataId::new();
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
                SqlValue::text(params.media_item_id.to_string()),
                SqlValue::text(&params.metadata.title),
                SqlValue::opt_integer(params.metadata.year),
                SqlValue::opt_integer(params.metadata.runtime),
                SqlValue::opt_text(params.metadata.overview.as_deref()),
                SqlValue::opt_text(params.metadata.poster_url.as_deref()),
                SqlValue::text(&params.metadata.provider_id),
                SqlValue::text(&params.metadata.provider),
                SqlValue::opt_text(params.metadata.release_date.as_deref()),
                match params.metadata.vote_average {
                    Some(v) => SqlValue::real(v),
                    None => SqlValue::null(),
                },
                SqlValue::opt_integer(params.metadata.vote_count),
                SqlValue::opt_text(params.metadata.content_rating.as_deref()),
                SqlValue::integer(if params.needs_review { 1 } else { 0 }),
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    // Read back the persisted row: ON CONFLICT (media_item_id) DO UPDATE keeps
    // the existing id and created_at stable, which the actor's u64 rows-affected
    // reply cannot report.
    media_metadata::find_by_media_item_id(pool, params.media_item_id.clone()).await
}

pub async fn insert_tv_show(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewTvShow,
) -> Result<TvShow, ModelError> {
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
                SqlValue::text(new.library_id.to_string()),
                SqlValue::text(&new.title),
                SqlValue::opt_text(new.provider_id.as_deref()),
                SqlValue::opt_text(new.provider.as_deref()),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(TvShow {
        id,
        library_id: new.library_id.clone(),
        title: new.title.clone(),
        provider_id: new.provider_id.clone(),
        provider: new.provider.clone(),
        poster_url: None,
        backdrop_url: None,
        overview: None,
        year: None,
        content_rating: None,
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
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

pub async fn insert_tv_season(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewTvSeason,
) -> Result<TvSeason, ModelError> {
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
                SqlValue::text(new.show_id.to_string()),
                SqlValue::integer(new.season_number),
                SqlValue::opt_text(new.provider_id.as_deref()),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(TvSeason {
        id,
        show_id: new.show_id.clone(),
        season_number: new.season_number,
        provider_id: new.provider_id.clone(),
        poster_url: None,
        backdrop_url: None,
        overview: None,
        name: None,
        year: None,
        air_date: None,
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

pub async fn insert_artist(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewArtist,
) -> Result<Artist, ModelError> {
    let id = ArtistId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::Artists,
            vec![
                "id",
                "name",
                "provider_id",
                "provider",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.name()),
                SqlValue::opt_text(new.provider_id()),
                SqlValue::opt_text(new.provider()),
                SqlValue::integer(new.created_at()),
                SqlValue::integer(new.updated_at()),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(Artist {
        id,
        name: new.name().to_owned(),
        provider_id: new.provider_id().map(str::to_owned),
        provider: new.provider().map(str::to_owned),
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

pub async fn insert_genre(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewGenre,
) -> Result<Genre, ModelError> {
    let id = GenreId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::Genres,
            vec!["id", "name", "created_at", "updated_at"],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(&new.name),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(Genre {
        id,
        name: new.name.clone(),
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

pub async fn insert_genres_batch(
    handle: &crate::write_actor::WriteActorHandle,
    genres: &[NewGenre],
) -> Result<Vec<Genre>, ModelError> {
    let mut out = Vec::with_capacity(genres.len());
    for g in genres {
        out.push(insert_genre(handle, g).await?);
    }
    Ok(out)
}

pub async fn insert_person(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewPerson,
) -> Result<Person, ModelError> {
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
                SqlValue::text(&new.name),
                SqlValue::opt_text(new.provider_id.as_deref()),
                SqlValue::opt_text(new.headshot_url.as_deref()),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(Person {
        id,
        name: new.name.clone(),
        provider_id: new.provider_id.clone(),
        headshot_url: new.headshot_url.clone(),
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

pub async fn insert_persons_batch(
    handle: &crate::write_actor::WriteActorHandle,
    persons: &[NewPerson],
) -> Result<Vec<Person>, ModelError> {
    let mut out = Vec::with_capacity(persons.len());
    for p in persons {
        out.push(insert_person(handle, p).await?);
    }
    Ok(out)
}

pub async fn insert_album(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewAlbum,
) -> Result<Album, ModelError> {
    let id = AlbumId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::Albums,
            vec![
                "id",
                "artist_id",
                "title",
                "year",
                "provider_id",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.artist_id().to_string()),
                SqlValue::text(new.title()),
                SqlValue::opt_integer(new.year()),
                SqlValue::opt_text(new.provider_id()),
                SqlValue::integer(new.created_at()),
                SqlValue::integer(new.updated_at()),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(Album {
        id,
        artist_id: new.artist_id(),
        title: new.title().to_owned(),
        year: new.year(),
        provider_id: new.provider_id().map(str::to_owned),
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

pub async fn tag_genre(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewMediaItemGenre,
) -> Result<MediaItemGenre, ModelError> {
    let id = MediaItemGenreId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::GenreTags,
            vec!["id", "media_item_id", "genre_id", "created_at"],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.media_item_id.to_string()),
                SqlValue::text(new.genre_id.to_string()),
                SqlValue::integer(new.created_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(MediaItemGenre {
        id,
        media_item_id: new.media_item_id.clone(),
        genre_id: new.genre_id.clone(),
        created_at: new.created_at,
    })
}

pub async fn tag_genres_batch(
    handle: &crate::write_actor::WriteActorHandle,
    tags: &[NewMediaItemGenre],
) -> Result<(), ModelError> {
    for t in tags {
        tag_genre(handle, t).await?;
    }
    Ok(())
}

pub async fn untag_genre(
    handle: &crate::write_actor::WriteActorHandle,
    media_item_id: ItemId,
    genre_id: GenreId,
) -> Result<bool, ModelError> {
    handle
        .delete(
            WritePriority::Low,
            TableName::GenreTags,
            vec!["media_item_id", "genre_id"],
            vec![
                SqlValue::text(media_item_id.to_string()),
                SqlValue::text(genre_id.to_string()),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
        .map(|n| n > 0)
}

pub async fn credit_as_cast(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewMediaItemCast,
) -> Result<MediaItemCast, ModelError> {
    if let Some(order) = new.billing_order {
        if order < 0 {
            return Err(ModelError::DatabaseError(
                "billing_order must be non-negative".to_string(),
            ));
        }
    }
    let id = MediaItemCastId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::MediaItemCast,
            vec![
                "id",
                "media_item_id",
                "person_id",
                "character_name",
                "billing_order",
                "created_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.media_item_id.to_string()),
                SqlValue::text(new.person_id.to_string()),
                SqlValue::opt_text(new.character_name.as_deref()),
                SqlValue::opt_integer(new.billing_order),
                SqlValue::integer(new.created_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(MediaItemCast {
        id,
        media_item_id: new.media_item_id.clone(),
        person_id: new.person_id.clone(),
        character_name: new.character_name.clone(),
        billing_order: new.billing_order,
        created_at: new.created_at,
    })
}

pub async fn credit_as_cast_batch(
    handle: &crate::write_actor::WriteActorHandle,
    credits: &[NewMediaItemCast],
) -> Result<(), ModelError> {
    for c in credits {
        credit_as_cast(handle, c).await?;
    }
    Ok(())
}

pub async fn credit_as_crew(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewMediaItemCrew,
) -> Result<MediaItemCrew, ModelError> {
    let id = MediaItemCrewId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::MediaItemCrew,
            vec!["id", "media_item_id", "person_id", "job", "created_at"],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.media_item_id.to_string()),
                SqlValue::text(new.person_id.to_string()),
                SqlValue::text(&new.job),
                SqlValue::integer(new.created_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(MediaItemCrew {
        id,
        media_item_id: new.media_item_id.clone(),
        person_id: new.person_id.clone(),
        job: new.job.clone(),
        created_at: new.created_at,
    })
}

pub async fn credit_as_crew_batch(
    handle: &crate::write_actor::WriteActorHandle,
    credits: &[NewMediaItemCrew],
) -> Result<(), ModelError> {
    for c in credits {
        credit_as_crew(handle, c).await?;
    }
    Ok(())
}

pub async fn uncredit_cast(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    params: &UncreditCastParams<'_>,
) -> Result<bool, ModelError> {
    let row: Option<(MediaItemCastId,)> = sqlx::query_as(
        "SELECT id FROM media_item_cast \
             WHERE media_item_id = ?1 AND person_id = ?2 \
               AND character_name IS NOT DISTINCT FROM ?3 \
             LIMIT 1",
    )
    .bind(&params.media_item_id)
    .bind(&params.person_id)
    .bind(params.character_name)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let Some((id,)) = row else {
        return Ok(false);
    };

    handle
        .delete(
            WritePriority::Low,
            TableName::MediaItemCast,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
        .map(|n| n > 0)
}

pub async fn uncredit_crew(
    handle: &crate::write_actor::WriteActorHandle,
    params: &UncreditCrewParams<'_>,
) -> Result<bool, ModelError> {
    handle
        .delete(
            WritePriority::Low,
            TableName::MediaItemCrew,
            vec!["media_item_id", "person_id", "job"],
            vec![
                SqlValue::text(params.media_item_id.to_string()),
                SqlValue::text(params.person_id.to_string()),
                SqlValue::text(params.job),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
        .map(|n| n > 0)
}

pub async fn link_item_to_season(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    params: &LinkToSeasonParams,
) -> Result<MediaItem, ModelError> {
    tv_season::find_by_id(pool, params.season_id.clone()).await?;
    let now = now_secs();
    handle
        .update(
            WritePriority::Low,
            TableName::MediaItems,
            vec!["season_id", "episode_number", "updated_at"],
            vec![
                SqlValue::text(params.season_id.to_string()),
                SqlValue::integer(params.episode_number),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![SqlValue::text(params.id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    media_item::find_by_id(pool, params.id.clone()).await
}

pub async fn link_item_to_album(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    params: &LinkToAlbumParams,
) -> Result<MediaItem, ModelError> {
    crate::models::album::find_by_id(pool, params.album_id.clone()).await?;
    let now = now_secs();
    handle
        .update(
            WritePriority::Low,
            TableName::MediaItems,
            vec!["album_id", "track_number", "updated_at"],
            vec![
                SqlValue::text(params.album_id.to_string()),
                SqlValue::integer(params.track_number),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![SqlValue::text(params.id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    media_item::find_by_id(pool, params.id.clone()).await
}
