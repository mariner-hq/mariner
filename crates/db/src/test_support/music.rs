use super::*;

/// `provider_id` stays `None`, and an artist matching the album's `artist_id`
/// must already exist (the repo validates the FK).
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

/// `provider_id` and `provider` stay `None`.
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
