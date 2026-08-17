//! Music service — artist/album/track browsing.
//!
//! One business capability: the music browse path (artists → albums →
//! tracks). Tracks are ordinary `media_items` with `album_id` set; artists
//! and albums are populated by the enrichment pipeline. Listing surfaces
//! enrich through the same batch path as every other item-returning endpoint.

use crate::domain::{AlbumId, ArtistId, LibraryId, UserId};
use crate::models::album::{self, Album};
use crate::models::artist::{self, Artist};
use crate::models::media_item::{self, FindByAlbumIdPaginated, FindByArtistIdPaginated};
use crate::parental::ContentRestriction;
use crate::services::browse::{enrich_items, PaginatedItemsResult};
use crate::services::ServiceError;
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

    /// List all artists, ordered by name, each with its album count.
    pub async fn list_artists(&self) -> Result<Vec<ArtistWithCount>, ServiceError> {
        let artists = artist::find_all(&self.pool).await?;
        let ids: Vec<ArtistId> = artists.iter().map(|a| a.id.clone()).collect();
        let counts = album::counts_by_artist_ids(&self.pool, &ids).await?;

        Ok(artists
            .into_iter()
            .map(|artist| ArtistWithCount {
                album_count: counts.get(&artist.id).copied().unwrap_or(0),
                artist,
            })
            .collect())
    }

    /// Fetch an artist with their albums, ordered by year then title.
    ///
    /// Returns `ModelError::ArtistNotFound` for a nonexistent artist.
    pub async fn get_artist(&self, id: ArtistId) -> Result<(Artist, Vec<Album>), ServiceError> {
        let artist = artist::find_by_id(&self.pool, id.clone()).await?;
        let albums = album::find_by_artist_id(&self.pool, id).await?;
        Ok((artist, albums))
    }

    /// List every track by an artist (across albums), paginated and fully
    /// enriched, ordered by album title then track number. `restriction`
    /// excludes restricted items at the query layer (a no-op for music, which
    /// has no ratings). `allowed` restricts to the viewer's granted libraries
    /// (MAR-033) — `None` (admins) is unrestricted.
    pub async fn list_artist_items(
        &self,
        artist_id: ArtistId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        allowed: Option<&[LibraryId]>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        artist::find_by_id(&self.pool, artist_id.clone()).await?;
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

    /// Fetch an album with its artist.
    ///
    /// Returns `ModelError::AlbumNotFound` for a nonexistent album.
    pub async fn get_album(&self, id: AlbumId) -> Result<(Album, Artist), ServiceError> {
        let album = album::find_by_id(&self.pool, id).await?;
        let artist = artist::find_by_id(&self.pool, album.artist_id.clone()).await?;
        Ok((album, artist))
    }

    /// List an album's tracks, paginated and fully enriched, ordered by track
    /// number. `restriction` excludes restricted items at the query layer (a
    /// no-op for music, which has no ratings). `allowed` restricts to the
    /// viewer's granted libraries (MAR-033) — `None` (admins) is unrestricted.
    pub async fn list_album_items(
        &self,
        album_id: AlbumId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        allowed: Option<&[LibraryId]>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        album::find_by_id(&self.pool, album_id.clone()).await?;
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
