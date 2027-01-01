use super::*;
use crate::parental::ContentRestriction;
use crate::{ItemId, JobId, UserId};
use mariner_db::models::download::{self, Download, DownloadWithUser};
use mariner_db::models::job as job_store;
use mariner_db::models::job::Job as JobRow;
use mariner_db::models::media_metadata;

impl DownloadService {
    pub async fn titles_for_item_ids(
        &self,
        item_ids: &[ItemId],
    ) -> Result<std::collections::HashMap<ItemId, String>, crate::services::ServiceError> {
        let metadata = media_metadata::find_by_media_item_ids(&self.pool, item_ids).await?;
        Ok(metadata
            .into_iter()
            .map(|m| (m.media_item_id, m.title))
            .collect())
    }

    pub async fn list_for_user(
        &self,
        user_id: UserId,
        restriction: Option<&ContentRestriction>,
        is_admin: bool,
        page: crate::PageWindow,
    ) -> Result<crate::Page<DownloadWithJob>, DownloadServiceError> {
        let visible = download::find_active_by_user(
            &self.pool,
            user_id,
            Self::now(),
            is_admin,
            restriction,
            page,
        )
        .await?;
        self.attach_jobs(page.finish(visible)).await
    }

    pub async fn list_all_admin(
        &self,
        page: crate::PageWindow,
    ) -> Result<crate::Page<DownloadWithUser>, DownloadServiceError> {
        Ok(page.finish(download::list_all(&self.pool, page).await?))
    }

    async fn attach_jobs(
        &self,
        page: crate::Page<Download>,
    ) -> Result<crate::Page<DownloadWithJob>, DownloadServiceError> {
        let crate::Page { items: rows, info } = page;
        let ids: Vec<JobId> = rows.iter().filter_map(|row| row.job_id.clone()).collect();
        let jobs = job_store::find_by_ids(&self.pool, &ids).await?;
        let by_id: std::collections::HashMap<JobId, JobRow> =
            jobs.into_iter().map(|job| (job.id.clone(), job)).collect();
        Ok(crate::Page {
            info,
            items: rows
                .into_iter()
                .map(|download| DownloadWithJob {
                    job: download
                        .job_id
                        .as_ref()
                        .and_then(|id| by_id.get(id).cloned()),
                    download,
                })
                .collect(),
        })
    }
}
