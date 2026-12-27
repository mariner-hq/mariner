//! Data types for playback resume state.

use crate::{ItemId, LibraryId, PlaybackStateId, UserId};

#[derive(Debug)]
pub struct PlaybackSnapshot {
    pub revision: i64,
    pub receipt: Option<String>,
    pub state: Option<PlaybackState>,
}

#[derive(Debug)]
pub enum PlaybackChange {
    Save {
        params: UpsertPlaybackState,
        replay: bool,
    },
    Reset(UserId, ItemId),
}

#[derive(Debug)]
pub struct PlaybackMutation {
    pub expected_revision: i64,
    pub receipt: Option<String>,
    pub change: PlaybackChange,
}

/// One resume row per (user, media item) pair. Both foreign keys cascade on
/// delete: a position has no identity of its own beyond the pair.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct PlaybackState {
    pub id: PlaybackStateId,
    pub user_id: UserId,
    pub media_item_id: ItemId,
    pub position_seconds: f64,
    pub duration_seconds: f64,
    /// Set at ≥95% of duration; completed rows leave continue-watching.
    pub completed: bool,
    /// Lifetime completed viewings for this pair, including before a reset.
    pub play_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// How an upsert treats the row's completion flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionUpdate {
    /// Progress update: replace `completed` with the threshold verdict.
    Set(bool),
    /// Session start: fresh rows are not completed; an existing row keeps its
    /// completion and play count.
    Preserve,
}

/// Inputs for a playback-position upsert. `updated_at` is caller-supplied so
/// callers control time; a conflict update replaces it but preserves the
/// original `created_at`.
#[derive(Debug, Clone)]
pub struct UpsertPlaybackState {
    pub user_id: UserId,
    pub media_item_id: ItemId,
    pub position_seconds: f64,
    pub duration_seconds: f64,
    pub completion: CompletionUpdate,
    pub updated_at: i64,
}

/// Per-user watch totals plus the last six calendar months (zero-padded).
///
/// `completed` flips at the 95% threshold, so rows get full-duration credit
/// ~5% early — acceptable for stats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserWatchStats {
    /// Seconds watched across every viewing, rewatches included.
    pub total_watched_seconds: i64,
    /// Distinct titles completed at least once.
    pub total_completed_items: i64,
    /// Completed viewings, rewatches included.
    pub total_plays: i64,
    pub monthly: Vec<MonthlyWatchStat>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthlyWatchStat {
    pub month: String, // "YYYY-MM"
    pub watched_seconds: i64,
}

/// Per-library watch totals for the admin watch-stats breakdown; counters
/// include rewatches.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct LibraryWatchStat {
    pub library_id: LibraryId,
    pub library_name: String,
    pub watched_seconds: i64,
    pub completed_items: i64,
    pub plays: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct TopWatchedTitle {
    pub media_item_id: ItemId,
    pub title: String,
    /// Provider poster URL; its presence means the item has artwork (the API
    /// DTO rewrites it to the local image route).
    pub poster_url: Option<String>,
    pub watched_seconds: i64,
    pub plays: i64,
}

/// Rich per-user watch stats for the admin user-detail Stats tab: the light
/// [`UserWatchStats`] plus in-progress count, a per-library breakdown, and the
/// top watched titles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminUserWatchStats {
    pub totals: UserWatchStats,
    /// Distinct items with lifetime plays or current progress, including both only once.
    pub total_started_items: i64,
    pub in_progress_items: i64,
    pub library_breakdown: Vec<LibraryWatchStat>,
    pub top_titles: Vec<TopWatchedTitle>,
}
