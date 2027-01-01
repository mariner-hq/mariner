use super::*;
use crate::{DownloadId, UserId};
use mariner_db::models::download::{self, Download};

impl DownloadService {
    /// Delete one owned download (artifact + row).
    pub async fn delete_download(
        &self,
        user_id: UserId,
        download_id: DownloadId,
    ) -> Result<bool, DownloadServiceError> {
        let row = download::find_by_id(&self.pool, download_id.clone()).await?;
        if row.user_id != user_id {
            return Err(DownloadServiceError::DownloadNotFound(
                download_id.to_string(),
            ));
        }
        self.delete_inner(row).await
    }

    /// Delete any download (admin).
    pub async fn delete_download_admin(
        &self,
        download_id: DownloadId,
    ) -> Result<bool, DownloadServiceError> {
        let row = download::find_by_id(&self.pool, download_id.clone()).await?;
        self.delete_inner(row).await
    }

    async fn delete_inner(&self, row: Download) -> Result<bool, DownloadServiceError> {
        if let Some(path) = &row.file_path
            && tokio::fs::try_exists(path).await.unwrap_or(false)
        {
            tokio::fs::remove_file(path)
                .await
                .map_err(|e| DownloadServiceError::IoError(e.to_string()))?;
        }
        let deleted = download::delete_by_id(self.wa()?, row.id.clone()).await?;
        if deleted {
            self.announce_removed(&row).await;
        }
        Ok(deleted)
    }

    pub(super) async fn purge(&self, row: &Download) {
        if let Some(path) = &row.file_path {
            let _ = tokio::fs::remove_file(path).await;
        }
        if let Some(wa) = self.write_actor.as_ref()
            && download::delete_by_id(wa, row.id.clone())
                .await
                .unwrap_or(false)
        {
            // Retention, expiry, eviction or a vanished artifact: tell the
            // owner the row is gone instead of waiting for the poll backstop.
            self.announce_removed(row).await;
        }
    }
}
