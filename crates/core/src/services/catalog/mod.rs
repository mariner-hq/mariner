//! Catalog, library, and metadata-view services: libraries, browsing, items,
//! shows, genres, people, collections, music, search, artwork, overrides, and
//! metadata enrichment.
//!
//! Modules are grouped into bounded-context directories; each child is
//! re-exported under its historical flat name, so
//! `services::catalog::<name>::…` call sites stay unchanged.

mod collections;
mod home_feed;
mod items;
mod libraries;

pub mod enrichment;
pub mod genre;
pub mod image;
pub mod music;
pub mod person;
pub mod show;

pub use collections::collection;
pub use collections::favorite;
pub use collections::smart_playlist;
pub use home_feed::home;
pub use home_feed::home_ordering;
pub use items::browse;
pub use items::item;
pub use items::overrides;
pub use items::search;
pub use items::technical_info;
pub use libraries::library;
pub use libraries::mount_health;
