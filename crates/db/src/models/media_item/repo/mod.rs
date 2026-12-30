//! MediaItem repository facade.
//!
//! Split by query family; every function is re-exported so `repo::<fn>`
//! resolves as before.

use super::model::{
    EpisodePosition, FindByAlbumIdPaginated, FindByArtistIdPaginated, FindBySeasonIdPaginated,
    FindByShowIdPaginated, InsertedMediaItem, MediaItem, MediaItemWithLibrary, NewMediaItem,
    NewScanCollision, NextEpisodeParams, RelinkCandidate, RelinkMediaItem, ResultKind,
    ScanCollisionView, ScanItemUpdate, ScanPreload, SearchByTitle, SearchMatch, UpdateMediaItem,
    UpdateSizeMtime,
};
use crate::models::error::ModelError;
use crate::models::media_metadata::{
    push_content_rating_filter, push_content_rating_filter_on, push_content_rating_join,
};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand, WritePriority};
use crate::{AlbumId, ArtistId, GenreId, ItemId, LibraryId, SeasonId, ShowId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use tokio::sync::oneshot;

mod browse;
mod crud;
mod duplicates;
mod filters;
mod health;
mod pipeline;
mod relations;
mod relink;
mod search;

pub use browse::*;
pub use crud::*;
pub use duplicates::*;
pub use filters::*;
pub use health::*;
pub use pipeline::*;
pub use relations::*;
pub use relink::*;
pub use search::*;
