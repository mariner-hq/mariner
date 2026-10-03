//! Music service — artist/album/track browsing.
//!
//! One business capability: the music browse path (artists → albums →
//! tracks). Tracks are ordinary `media_items` with `album_id` set; artists
//! and albums are populated by the enrichment pipeline. Listing surfaces
//! enrich through the same batch path as every other item-returning endpoint.

use crate::parental::ContentRestriction;
use crate::services::browse::{enrich_items, PaginatedItemsResult};
use crate::services::ServiceError;
use crate::{AlbumId, ArtistId, LibraryId, UserId};
use mariner_db::models::album::{self, Album};
use mariner_db::models::artist::{self, Artist};
use mariner_db::models::media_item::{self, FindByAlbumIdPaginated, FindByArtistIdPaginated};
use sqlx::SqlitePool;

/// An artist paired with its album count.
#[derive(Debug, Clone)]
pub struct ArtistWithCount {
    /// The artist row.
    pub artist: Artist,
    /// Number of albums by the artist.
    pub album_count: i64,
}

/// Music capability: artist/album listings and track browsing.
#[derive(Clone)]
pub struct MusicService {
    pool: SqlitePool,
}

impl MusicService {
    /// Create a music service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// List the artists the viewer may see, ordered by name, each with the
    /// count of its albums that have at least one track the viewer may see.
    ///
    /// `restriction` excludes restricted tracks at the query layer (a no-op
    /// for music, which has no ratings). `allowed` restricts to the viewer's
    /// granted libraries (MAR-033) — `None` (admins) is unrestricted. An
    /// artist with no visible track is omitted entirely rather than shown
    /// with a zero album count.
    pub async fn list_artists(
        &self,
        restriction: Option<&ContentRestriction>,
        allowed: Option<&[LibraryId]>,
    ) -> Result<Vec<ArtistWithCount>, ServiceError> {
        let artists = artist::find_all_visible(&self.pool, restriction, allowed).await?;
        let ids: Vec<ArtistId> = artists.iter().map(|a| a.id.clone()).collect();
        let counts =
            album::counts_by_artist_ids_visible(&self.pool, &ids, restriction, allowed).await?;

        Ok(artists
            .into_iter()
            .map(|artist| ArtistWithCount {
                album_count: counts.get(&artist.id).copied().unwrap_or(0),
                artist,
            })
            .collect())
    }

    /// Fetch an artist with the albums the viewer may see, ordered by year
    /// then title.
    ///
    /// `restriction` excludes restricted tracks at the query layer (a no-op
    /// for music, which has no ratings). `allowed` restricts to the viewer's
    /// granted libraries (MAR-033) — `None` (admins) is unrestricted.
    ///
    /// Returns `ModelError::ArtistNotFound` for a nonexistent artist, and the
    /// same error for an artist with no visible track (ADR-061).
    pub async fn get_artist(
        &self,
        id: ArtistId,
        restriction: Option<&ContentRestriction>,
        allowed: Option<&[LibraryId]>,
    ) -> Result<(Artist, Vec<Album>), ServiceError> {
        let artist =
            artist::find_by_id_visible(&self.pool, id.clone(), restriction, allowed).await?;
        let albums = album::find_by_artist_id_visible(&self.pool, id, restriction, allowed).await?;
        Ok((artist, albums))
    }

    /// List every track by an artist (across albums), paginated and fully
    /// enriched, ordered by album title then track number. `restriction`
    /// excludes restricted items at the query layer (a no-op for music, which
    /// has no ratings). `allowed` restricts to the viewer's granted libraries
    /// (MAR-033) — `None` (admins) is unrestricted.
    ///
    /// Returns `ModelError::ArtistNotFound` for a nonexistent artist, and the
    /// same error for an artist with no visible track (ADR-061).
    pub async fn list_artist_items(
        &self,
        artist_id: ArtistId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        allowed: Option<&[LibraryId]>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        artist::find_by_id_visible(&self.pool, artist_id.clone(), restriction, allowed).await?;
        let total =
            media_item::count_by_artist_id(&self.pool, artist_id.clone(), restriction, allowed)
                .await?;
        let items = media_item::find_by_artist_id_paginated(
            &self.pool,
            &FindByArtistIdPaginated {
                artist_id,
                offset,
                limit,
            },
            restriction,
            allowed,
        )
        .await?;
        let items = enrich_items(&self.pool, items, viewer).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
        })
    }

    /// Fetch an album with its artist, scoped to the viewer.
    ///
    /// `restriction` excludes restricted tracks at the query layer (a no-op
    /// for music, which has no ratings). `allowed` restricts to the viewer's
    /// granted libraries (MAR-033) — `None` (admins) is unrestricted.
    ///
    /// Returns `ModelError::AlbumNotFound` for a nonexistent album, and the
    /// same error for an album with no visible track (ADR-061).
    pub async fn get_album(
        &self,
        id: AlbumId,
        restriction: Option<&ContentRestriction>,
        allowed: Option<&[LibraryId]>,
    ) -> Result<(Album, Artist), ServiceError> {
        let album = album::find_by_id_visible(&self.pool, id.clone(), restriction, allowed).await?;
        let artist =
            artist::find_by_id_visible(&self.pool, album.artist_id.clone(), restriction, allowed)
                .await?;
        Ok((album, artist))
    }

    /// List an album's tracks, paginated and fully enriched, ordered by track
    /// number. `restriction` excludes restricted items at the query layer (a
    /// no-op for music, which has no ratings). `allowed` restricts to the
    /// viewer's granted libraries (MAR-033) — `None` (admins) is unrestricted.
    ///
    /// Returns `ModelError::AlbumNotFound` for a nonexistent album, and the
    /// same error for an album with no visible track (ADR-061).
    pub async fn list_album_items(
        &self,
        album_id: AlbumId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        allowed: Option<&[LibraryId]>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        album::find_by_id_visible(&self.pool, album_id.clone(), restriction, allowed).await?;
        let total =
            media_item::count_by_album_id(&self.pool, album_id.clone(), restriction, allowed)
                .await?;
        let items = media_item::find_by_album_id_paginated(
            &self.pool,
            &FindByAlbumIdPaginated {
                album_id,
                offset,
                limit,
            },
            restriction,
            allowed,
        )
        .await?;
        let items = enrich_items(&self.pool, items, viewer).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use mariner_db::models::error::ModelError;
    use mariner_db::models::LibraryType;

    /// Seed a music library with one artist → one album → one track, and
    /// return their ids.
    async fn seed_music(db: &test_support::TestDb) -> (LibraryId, ArtistId, AlbumId) {
        let t = test_support::now_secs();
        let library = test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;
        let artist = test_support::seed_artist(&db.handle, "Radiohead").await;
        let album = test_support::insert_album(
            &db.handle,
            &mariner_db::models::NewAlbum::builder()
                .artist_id(artist.id.clone())
                .title("OK Computer")
                .year(Some(1997))
                .provider_id(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewAlbum"),
        )
        .await
        .expect("insert album");
        test_support::seed_media_item_with(
            &db.handle,
            &library.id,
            "/music/ok_computer/01-airbag.flac",
            test_support::SeedMediaItemOptions {
                album_id: Some(album.id.clone()),
                track_number: Some(1),
                ..Default::default()
            },
        )
        .await;

        (library.id, artist.id, album.id)
    }

    #[tokio::test]
    async fn list_artist_items_hides_an_artist_with_no_granted_track() {
        let db = test_support::test_db().await;
        let (_library, artist_id, _album_id) = seed_music(&db).await;
        let service = MusicService::new(db.pool.clone());

        // A standard viewer granted nothing: the artist does not exist, so the
        // items listing is a 404 rather than an empty 200.
        let no_grants: [LibraryId; 0] = [];
        let err = service
            .list_artist_items(artist_id, 0, 20, None, None, Some(&no_grants))
            .await
            .expect_err("an ungranted artist is not found");
        assert!(
            matches!(err, ServiceError::Repository(ModelError::ArtistNotFound(_))),
            "expected ArtistNotFound, got: {err}"
        );
    }

    #[tokio::test]
    async fn list_album_items_hides_an_album_with_no_granted_track() {
        let db = test_support::test_db().await;
        let (_library, _artist_id, album_id) = seed_music(&db).await;
        let service = MusicService::new(db.pool.clone());

        let no_grants: [LibraryId; 0] = [];
        let err = service
            .list_album_items(album_id, 0, 20, None, None, Some(&no_grants))
            .await
            .expect_err("an ungranted album is not found");
        assert!(
            matches!(err, ServiceError::Repository(ModelError::AlbumNotFound(_))),
            "expected AlbumNotFound, got: {err}"
        );
    }

    #[tokio::test]
    async fn list_artist_items_returns_tracks_for_the_unrestricted_viewer() {
        let db = test_support::test_db().await;
        let (_library, artist_id, _album_id) = seed_music(&db).await;
        let service = MusicService::new(db.pool.clone());

        // `allowed = None` is the admin/unrestricted path — it still serves.
        let result = service
            .list_artist_items(artist_id, 0, 20, None, None, None)
            .await
            .expect("the unrestricted viewer sees the tracks");
        assert_eq!(result.total, 1);
        assert_eq!(result.items.len(), 1);
    }

    #[tokio::test]
    async fn list_album_items_returns_tracks_for_the_unrestricted_viewer() {
        let db = test_support::test_db().await;
        let (_library, _artist_id, album_id) = seed_music(&db).await;
        let service = MusicService::new(db.pool.clone());

        let result = service
            .list_album_items(album_id, 0, 20, None, None, None)
            .await
            .expect("the unrestricted viewer sees the tracks");
        assert_eq!(result.total, 1);
        assert_eq!(result.items.len(), 1);
    }

    #[tokio::test]
    async fn list_items_returns_tracks_after_the_library_is_granted() {
        let db = test_support::test_db().await;
        let (library_id, artist_id, album_id) = seed_music(&db).await;
        let service = MusicService::new(db.pool.clone());

        let no_grants: [LibraryId; 0] = [];
        assert!(
            service
                .list_artist_items(artist_id.clone(), 0, 20, None, None, Some(&no_grants))
                .await
                .is_err(),
            "no grants hides the artist's items"
        );

        let allowed = [library_id];
        let by_artist = service
            .list_artist_items(artist_id, 0, 20, None, None, Some(&allowed))
            .await
            .expect("granting the library exposes the artist's items");
        assert_eq!(by_artist.total, 1);

        let by_album = service
            .list_album_items(album_id, 0, 20, None, None, Some(&allowed))
            .await
            .expect("granting the library exposes the album's items");
        assert_eq!(by_album.total, 1);
    }
}
