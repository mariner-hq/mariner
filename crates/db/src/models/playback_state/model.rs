//! Data types for playback resume state; the repository lives in the sibling
//! [`repo`] module.

use crate::{ItemId, LibraryId, PlaybackStateId, UserId};

/// One resume row per (user, media item) pair.
///
/// A playback position has no identity of its own beyond the (user, item)
/// pair, so unlike a [`Collection`](crate::models::Collection) both foreign
/// keys cascade on delete (same reasoning as favorites).
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct PlaybackState {
    pub id: PlaybackStateId,
    pub user_id: UserId,
    pub media_item_id: ItemId,
    /// Resume position in seconds, fractional.
    pub position_seconds: f64,
    /// Item duration in seconds as reported by the player, fractional.
    pub duration_seconds: f64,
    /// True once a position update reached ≥95% of duration. Completed rows
    /// leave the continue-watching surface.
    pub completed: bool,
    /// Number of completed viewings for this pair. 1 after a first-watch
    /// completion, incremented on each rewatch completion, so stats can count
    /// plays rather than distinct titles.
    pub play_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Inputs for a playback-position upsert.
///
/// `updated_at` is caller-supplied so callers control time (the service
/// passes `util::now_secs`; tests pass explicit timestamps). A fresh
/// insert binds it for both `created_at` and `updated_at`; a conflict
/// update replaces `updated_at` and preserves the original `created_at`
/// (same convention as the `media_technical_info` upsert).
#[derive(Debug, Clone)]
pub struct UpsertPlaybackState {
    pub user_id: UserId,
    pub media_item_id: ItemId,
    pub position_seconds: f64,
    pub duration_seconds: f64,
    pub completed: bool,
    pub updated_at: i64,
}

/// Per-user watch totals: completed items + watched seconds, plus the last six
/// calendar months of watched seconds (zero-padded).
///
/// `completed` flips at the 95% threshold (PlaybackService constant), so rows
/// get full-duration credit ~5% early — acceptable for stats; the UI copy says
/// so rather than discounting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserWatchStats {
    /// Total seconds watched across every viewing, rewatches included
    /// (`duration × play_count`).
    pub total_watched_seconds: i64,
    /// Distinct titles completed at least once (`COUNT(*)`).
    pub total_completed_items: i64,
    /// Total completed viewings, rewatches included (`SUM(play_count)`).
    pub total_plays: i64,
    pub monthly: Vec<MonthlyWatchStat>,
}

/// One calendar month of watched seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthlyWatchStat {
    pub month: String, // "YYYY-MM"
    pub watched_seconds: i64,
}

/// Per-library watch totals for the admin watch-stats breakdown.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct LibraryWatchStat {
    pub library_id: LibraryId,
    pub library_name: String,
    /// Seconds watched across every viewing (rewatches included).
    pub watched_seconds: i64,
    /// Distinct titles completed.
    pub completed_items: i64,
    /// Total completed viewings (rewatches included).
    pub plays: i64,
}

/// A most-watched title for the admin watch-stats surface.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct TopWatchedTitle {
    pub media_item_id: ItemId,
    pub title: String,
    /// Provider-origin poster URL. Its presence signals the item has artwork;
    /// the API DTO rewrites it to the local image route.
    pub poster_url: Option<String>,
    /// Seconds watched across every viewing (rewatches included).
    pub watched_seconds: i64,
    /// Completed viewings of this title (rewatches included).
    pub plays: i64,
}

/// Rich per-user watch stats for the admin user-detail Stats tab — the light
/// [`UserWatchStats`] plus in-progress count, a per-library breakdown, and the
/// top watched titles. The self-service path keeps the lighter type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminUserWatchStats {
    pub totals: UserWatchStats,
    pub in_progress_items: i64,
    pub library_breakdown: Vec<LibraryWatchStat>,
    pub top_titles: Vec<TopWatchedTitle>,
}
