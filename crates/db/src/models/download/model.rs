/// A record of a download that was (or is being) cached on the server.
///
/// One row per download event. Multiple downloads of the same item to the
/// same device produce multiple rows — no UNIQUE constraint (re-downloads
/// after expiry are normal).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Download {
    pub id: crate::DownloadId,
    pub user_id: crate::UserId,
    pub media_item_id: crate::ItemId,
    pub device_id: String,
    pub file_path: String,
    pub file_size: i64,
    /// Quality tier name from the shared HLS ladder (e.g. `"720p"`), if chosen.
    pub tier_name: Option<String>,
    /// Subtitle track burned into the video, if one was selected.
    pub subtitle_track_id: Option<crate::SubtitleId>,
    pub created_at: i64,
    pub expires_at: i64,
}

/// A download joined with its owning user's username — the admin download
/// list row.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct DownloadWithUser {
    pub id: crate::DownloadId,
    pub user_id: crate::UserId,
    pub media_item_id: crate::ItemId,
    pub device_id: String,
    pub file_path: String,
    pub file_size: i64,
    pub tier_name: Option<String>,
    pub subtitle_track_id: Option<crate::SubtitleId>,
    pub created_at: i64,
    pub expires_at: i64,
    pub username: String,
}

/// Input for inserting a new download record.
#[derive(Debug, Clone)]
pub struct NewDownload {
    pub user_id: crate::UserId,
    pub media_item_id: crate::ItemId,
    pub device_id: String,
    pub file_path: String,
    pub file_size: i64,
    /// Quality tier name from the shared HLS ladder, if chosen.
    pub tier_name: Option<String>,
    /// Subtitle track burned into the video, if one was selected.
    pub subtitle_track_id: Option<crate::SubtitleId>,
    pub created_at: i64,
    pub expires_at: i64,
}
