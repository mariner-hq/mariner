//! Data types for playback resume state (ADR-023: this module holds types
//! only; the repository lives in the sibling [`repo`] module).

use crate::domain::{ItemId, PlaybackStateId, UserId};

/// One resume row per (user, media item) pair — MAR-025.
///
/// A playback position has no identity of its own beyond the (user, item)
/// pair, so unlike a [`Collection`](crate::models::Collection) both foreign
/// keys cascade on delete (same reasoning as MAR-022's favorites).
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct PlaybackState {
    pub id: PlaybackStateId,
    pub user_id: UserId,
    pub media_item_id: ItemId,
    /// Resume position in seconds, fractional.
    pub position_seconds: f64,
    /// Item duration in seconds as reported by the player, fractional.
    pub duration_seconds: f64,
    /// True once a position update reached ≥95% of duration (MAR-025
    /// completion threshold). Completed rows leave the continue-watching
    /// surface.
    pub completed: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Inputs for a playback-position upsert (ADR-020 — the values form one
/// cohesive write).
///
/// `updated_at` is caller-supplied so callers control time (the service
/// passes `util::now_secs()`; tests pass explicit timestamps). A fresh
/// insert binds it for both `created_at` and `updated_at`; a conflict
/// update replaces `updated_at` and preserves the original `created_at`
/// (same convention as the `media_technical_info` upsert, MAR-021).
#[derive(Debug, Clone)]
pub struct UpsertPlaybackState {
    pub user_id: UserId,
    pub media_item_id: ItemId,
    pub position_seconds: f64,
    pub duration_seconds: f64,
    pub completed: bool,
    pub updated_at: i64,
}
