use super::*;

/// Seed an album with sensible defaults.
///
/// `provider_id` defaults to `None`. An artist matching the album's
/// `artist_id` must exist before calling this factory (the repo validates
/// the FK inside its transaction).
pub async fn seed_album(handle: &crate::write_actor::WriteActorHandle, name: &str) -> Album {
    // The album insert requires an existing artist, so create one inline.
    let artist = seed_artist(handle, &format!("{name} Artist")).await;
    let now = now_secs();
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
                SqlValue::text(artist.id.to_string()),
                SqlValue::text(name),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_album: insert must succeed");
    Album {
        id,
        artist_id: artist.id,
        title: name.to_owned(),
        year: None,
        provider_id: None,
        created_at: now,
        updated_at: now,
    }
}

/// Seed an artist with sensible defaults.
///
/// `provider_id` and `provider` default to `None`.
pub async fn seed_artist(handle: &crate::write_actor::WriteActorHandle, name: &str) -> Artist {
    let now = now_secs();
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
                SqlValue::text(name),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_artist: insert must succeed");
    Artist {
        id,
        name: name.to_owned(),
        provider_id: None,
        provider: None,
        created_at: now,
        updated_at: now,
    }
}
