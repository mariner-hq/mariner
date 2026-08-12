//! Music service — artist/album/track browsing (MAR-018, ADR-022/027).
//!
//! One business capability: the music browse path (artists → albums →
//! tracks). Tracks are ordinary `media_items` with `album_id` set; artists
//! and albums are populated by the enrichment pipeline. Listing surfaces
//! enrich through the same batch path as every other item-returning endpoint.

use crate::domain::{AlbumId, ArtistId};
use crate::models::album::{self, Album};
use crate::models::artist::{self, Artist};
use crate::models::media_item::{self, FindByAlbumIdPaginated, FindByArtistIdPaginated};
use crate::parental::ContentRestriction;
use crate::services::browse::{enrich_items, PaginatedItemsResult};
use crate::services::ServiceError;
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;

/// An artist paired with its album count.
#[derive(Debug, Clone)]
pub struct ArtistWithCount {
    /// The artist row.
    pub artist: Artist,
    /// Number of albums by the artist.
    pub album_count: i64,
}

/// Music capability: artist/album listings and track browsing (ADR-027).
#[derive(Clone)]
pub struct MusicService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl MusicService {
    /// Create a music service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    /// Attach the handle. Called from main.rs after AppState construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> &WriteActorHandle {
        self.write_actor
            .as_ref()
            .expect("write_actor not set — call with_write_actor() before any write")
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
    /// (MAR-034) excludes restricted items at the query layer (a no-op for
    /// music, which has no ratings).
    pub async fn list_artist_items(
        &self,
        artist_id: ArtistId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        artist::find_by_id(&self.pool, artist_id.clone()).await?;
        let total =
            media_item::count_by_artist_id(&self.pool, artist_id.clone(), restriction).await?;
        let items = media_item::find_by_artist_id_paginated(
            &self.pool,
            &FindByArtistIdPaginated {
                artist_id,
                offset,
                limit,
            },
            restriction,
        )
        .await?;
        let items = enrich_items(&self.pool, self.wa(), items).await?;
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
    /// number. `restriction` (MAR-034) excludes restricted items at the query
    /// layer (a no-op for music, which has no ratings).
    pub async fn list_album_items(
        &self,
        album_id: AlbumId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        album::find_by_id(&self.pool, album_id.clone()).await?;
        let total =
            media_item::count_by_album_id(&self.pool, album_id.clone(), restriction).await?;
        let items = media_item::find_by_album_id_paginated(
            &self.pool,
            &FindByAlbumIdPaginated {
                album_id,
                offset,
                limit,
            },
            restriction,
        )
        .await?;
        let items = enrich_items(&self.pool, self.wa(), items).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
        })
    }
}
