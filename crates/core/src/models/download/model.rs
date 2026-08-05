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
    pub created_at: i64,
    pub expires_at: i64,
}

/// Input for inserting a new download record.
#[derive(Debug, Clone)]
pub struct NewDownload {
    pub user_id: crate::UserId,
    pub media_item_id: crate::ItemId,
    pub device_id: String,
    pub file_path: String,
    pub file_size: i64,
    pub created_at: i64,
    pub expires_at: i64,
}
