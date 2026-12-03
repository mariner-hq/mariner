//! Artwork/image variant read model; all writes go through the WriteActor's
//! `insert_images`.

mod model;
mod repo;

pub use model::{CachedImageRow, MediaImage};

pub use repo::*;
