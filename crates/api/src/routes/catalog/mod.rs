//! Catalog resource routes: libraries, browsing, items, shows, genres, people,
//! collections, music, search, artwork, overrides, scanning, and enrichment.
//!
//! Modules are grouped into bounded-context directories; each child is
//! re-exported under its historical flat name, so `routes::catalog::<name>` call
//! sites and the router composition stay unchanged.

mod collection;
mod item;
mod library;
mod metadata;

pub mod genres;
pub mod home;
pub mod images;
pub mod music;
pub mod people;
pub mod shows;

pub use collection::collections;
pub use collection::favorites;
pub use collection::smart_playlists;
pub use item::browse;
pub use item::items;
pub use item::markers;
pub use item::search;
pub use item::technical_info;
pub use library::libraries;
pub use library::scan;
pub use metadata::enrichment;
pub use metadata::overrides;
