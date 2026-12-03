//! Trickplay thumbnail data — one row per media item.
//!
//! The sprite sheet and its per-frame manifest live on the row; a missing or
//! stale `source_mtime` row is also the durable "still needs a sprite" signal.

use crate::{ItemId, TrickplayId};

/// The sprite JPEG lives on disk under the configured trickplay cache dir and
/// `sprite_path` is relative to that root; `manifest_json` is stored inline so the
/// serve endpoint needs no second filesystem read.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct TrickplayData {
    pub id: TrickplayId,
    pub media_item_id: ItemId,
    pub frame_count: i64,
    /// Sampling interval in seconds (e.g. 10).
    pub interval_seconds: i64,
    pub thumb_width: i64,
    pub thumb_height: i64,
    /// Columns in the sprite grid.
    pub tile_columns: i64,
    /// Computed: ceil(frame_count / tile_columns).
    pub tile_rows: i64,
    pub sprite_path: String,
    pub manifest_json: String,
    /// Source file's mtime at generation time (freshness guard).
    pub source_mtime: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The JPEG has already been written to disk at `sprite_path` by the subprocess
/// runner; the caller stores this struct into `trickplay_data`.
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
