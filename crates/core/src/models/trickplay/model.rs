//! Trickplay thumbnails data model.
//!
//! One row per media item (1:1) — the sprite sheet path and per-frame
//! manifest stored inline. Generation is on-demand (serve-404) + the manual
//! admin pass; the DB row is also the durable "pending" signal (a missing or
//! stale `source_mtime` row means the item still needs a sprite).

use crate::domain::{ItemId, TrickplayId};

/// One trickplay sprite sheet entry for a media item.
///
/// The sprite JPEG lives on disk under the configured `[trickplay] cache_dir`;
/// `sprite_path` records its location relative to that root. `manifest_json`
/// is the array of `[{t, x, y}]` frame entries, stored inline so the serve
/// endpoint returns it without a second filesystem read.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct TrickplayData {
    pub id: TrickplayId,
    pub media_item_id: ItemId,
    /// Total thumbnail frames in the sprite sheet.
    pub frame_count: i64,
    /// Sampling interval in seconds (e.g., 10).
    pub interval_seconds: i64,
    /// Width of each thumbnail in pixels (e.g., 320).
    pub thumb_width: i64,
    /// Height of each thumbnail in pixels (e.g., 180).
    pub thumb_height: i64,
    /// Columns in the sprite grid (e.g., 10 tiles wide).
    pub tile_columns: i64,
    /// Rows in the sprite grid (computed: ceil(frame_count / tile_columns)).
    pub tile_rows: i64,
    /// Path to the sprite sheet JPEG, relative to the trickplay cache dir.
    pub sprite_path: String,
    /// JSON array of `[{ "t": seconds, "x": px, "y": px }, ...]`.
    pub manifest_json: String,
    /// Source file's mtime at generation time (freshness guard).
    pub source_mtime: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Output of a successful trickplay sprite generation.
///
/// The sprite sheet JPEG has already been written to disk at `sprite_path`
/// by the subprocess runner. The manifest is derived from the generation
/// parameters — the caller stores this struct into `trickplay_data`.
#[derive(Debug, Clone)]
pub struct TrickplaySpriteResult {
    pub frame_count: i64,
    pub interval_seconds: i64,
    pub thumb_width: i64,
    pub thumb_height: i64,
    pub tile_columns: i64,
    pub tile_rows: i64,
    pub sprite_path: String,
    pub manifest_json: String,
}
