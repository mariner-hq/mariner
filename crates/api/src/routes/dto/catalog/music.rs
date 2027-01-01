use super::*;

/// A music artist as exposed over the API — includes album count for UI badges.
#[derive(Debug, Serialize, ToSchema)]
pub struct ArtistResponse {
    pub id: String,
    pub name: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub album_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A music album as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlbumResponse {
    pub id: String,
    pub artist_id: String,
    pub title: String,
    pub year: Option<i64>,
    pub provider_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Lightweight artist reference for embedding in album detail.
#[derive(Debug, Serialize, ToSchema)]
pub struct ArtistSummary {
    pub id: String,
    pub name: String,
}

/// An artist with their albums attached — the artist-detail response.
#[derive(Debug, Serialize, ToSchema)]
pub struct ArtistDetailResponse {
    pub offset: i64,
    pub artist: ArtistResponse,
    #[schema(required)]
    pub albums: Vec<AlbumResponse>,
}

/// An album with its artist attached — the album-detail response.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlbumDetailResponse {
    pub album: AlbumResponse,
    pub artist: ArtistSummary,
}

impl ArtistResponse {
    /// Build an `ArtistResponse` from a domain artist and its album count.
    pub fn from_artist(artist: &Artist, album_count: i64) -> Self {
        ArtistResponse {
            id: artist.id.to_string(),
            name: artist.name.clone(),
            provider_id: artist.provider_id.clone(),
            provider: artist.provider.clone(),
            album_count,
            created_at: artist.created_at,
            updated_at: artist.updated_at,
        }
    }
}

impl AlbumResponse {
    /// Build an `AlbumResponse` from a domain album.
    pub fn from_album(album: &Album) -> Self {
        AlbumResponse {
            id: album.id.to_string(),
            artist_id: album.artist_id.to_string(),
            title: album.title.clone(),
            year: album.year,
            provider_id: album.provider_id.clone(),
            created_at: album.created_at,
            updated_at: album.updated_at,
        }
    }
}

impl ArtistDetailResponse {
    /// Build an `ArtistDetailResponse` from a domain artist and their albums.
    pub fn from_artist_and_albums(
        artist: &Artist,
        album_count: i64,
        albums: &[Album],
        offset: i64,
    ) -> Self {
        ArtistDetailResponse {
            offset,
            artist: ArtistResponse::from_artist(artist, album_count),
            albums: albums.iter().map(AlbumResponse::from_album).collect(),
        }
    }
}

impl AlbumDetailResponse {
    /// Build an `AlbumDetailResponse` from a domain album and its artist.
    pub fn from_album_and_artist(album: &Album, artist: &Artist) -> Self {
        AlbumDetailResponse {
            album: AlbumResponse::from_album(album),
            artist: ArtistSummary {
                id: artist.id.to_string(),
                name: artist.name.clone(),
            },
        }
    }
}
