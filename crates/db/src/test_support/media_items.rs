use super::*;

/// Overrides for [`seed_media_item_with`]; every field has a sensible default, so
/// tests set only what they care about.
#[derive(Debug, Clone)]
pub struct SeedMediaItemOptions {
    pub size: i64,
    pub mtime: i64,
    pub season_id: Option<SeasonId>,
    pub episode_number: Option<i64>,
    pub album_id: Option<AlbumId>,
    pub track_number: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Default for SeedMediaItemOptions {
    fn default() -> Self {
        let now = now_secs();
        Self {
            size: 1_000_000,
            mtime: now,
            season_id: None,
            episode_number: None,
            album_id: None,
            track_number: None,
            created_at: now,
            updated_at: now,
        }
    }
}

/// An item linked to the given library, with defaults for size, mtime and the
/// optional season/album/track links.
pub async fn seed_media_item(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: &LibraryId,
    path: &str,
) -> MediaItem {
    seed_media_item_with(handle, library_id, path, SeedMediaItemOptions::default()).await
}

/// The escape hatch for tests needing season/episode/album/track links, size or
/// explicit timestamps.
pub async fn seed_media_item_with(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: &LibraryId,
    path: &str,
    options: SeedMediaItemOptions,
) -> MediaItem {
    media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(library_id.clone())
            .path(path.to_owned())
            .size(options.size)
            .mtime(options.mtime)
            .season_id(options.season_id)
            .episode_number(options.episode_number)
            .album_id(options.album_id)
            .track_number(options.track_number)
            .created_at(options.created_at)
            .updated_at(options.updated_at)
            .build()
            .expect("seed_media_item_with: builder must not fail"),
    )
    .await
    .expect("seed_media_item_with: insert must succeed")
}

/// Artwork that exists ONLY in the metadata `poster_url` column, with no
/// `media_item_images` row — the shape the image service materializes on first serve.
pub async fn seed_item_with_stored_poster(
    handle: &crate::write_actor::WriteActorHandle,
    title: &str,
    poster_url: &str,
) -> ItemId {
    let lib = seed_library(handle, "Movies", LibraryType::Movie, "").await;
    let item = seed_media_item(handle, &lib.id, "/movies/stored-poster.mkv").await;
    let now = now_secs();
    insert_media_metadata(
        handle,
        &NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title(title.to_owned())
            .poster_url(Some(poster_url.to_owned()))
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("valid metadata"),
    )
    .await
    .expect("seed stored-poster metadata");
    item.id
}
