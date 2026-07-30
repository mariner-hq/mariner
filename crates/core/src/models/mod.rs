//! Domain model types and repository functions mirroring the database schema.
//!
//! Per ADR-014, each module under `models/` owns both the struct definition
//! and every typed async function (insert, find-by-x, update) for that table.
//! No raw `sqlx::query`/`sqlx::query_as` call lives outside these files.

pub mod collection;
pub mod error;
pub mod library;
pub mod media_item;
pub mod media_metadata;
pub mod metadata_override;
pub mod user;

pub use collection::{Collection, CollectionItem, NewCollection, NewCollectionItem};
pub use error::ModelError;
pub use library::{Library, LibraryType, NewLibrary};
pub use media_item::{MediaItem, MediaItemWithLibrary, NewMediaItem, ScanPreload};
pub use media_metadata::{MediaMetadata, NewMediaMetadata, UpdateMediaMetadata};
pub use metadata_override::{
    EffectiveMetadata, MetadataOverride, NewMetadataOverride, OVERRIDE_FIELDS,
};
pub use user::{NewUser, User};
