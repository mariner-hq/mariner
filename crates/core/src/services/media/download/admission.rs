use super::*;
use crate::parental::ContentRestriction;
use crate::{DownloadId, ItemId};
use mariner_db::models::download::{self, NewDownload};
use mariner_db::models::job as job_store;

impl DownloadService {
    // Prepared copies

    /// Enqueue a prepared copy, or return a reusable/in-flight one.
    pub async fn request_download(
        &self,
        actor: &DownloadActor,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        request: DownloadRequest,
    ) -> Result<DownloadWithJob, DownloadServiceError> {
        // Admission is rare (a person clicking download), so one lock is cheapest.
        let _guard = self.request_lock.lock().await;

        let item = self
            .authorize_present_item(
                &item_id,
                restriction,
                Some((&actor.user_id, actor.is_admin)),
            )
            .await?;
        let rendition = self.build_rendition(&item, &request).await?;
        let now = Self::now();
        let hash = rendition.hash();

        // Reuse a live ready artifact for the same rendition.
        if let Some(existing) =
            download::find_ready_for_rendition(&self.pool, &actor.user_id, &item_id, &hash, now)
                .await?
        {
            if self.artifact_is_present(&existing).await {
                return self.with_job(existing).await;
            }
            // Ready in the database but gone on disk: reclaim the row instead of
            // handing the caller a 404 on Save.
            self.purge(&existing).await;
        }

        let dedupe_key = format!(
            "download:{}:{}:{}",
            actor.user_id.as_str(),
            item_id.as_str(),
            hash
        );
        if let Some(existing_job) =
            job_store::find_active_by_dedupe_key(&self.pool, &dedupe_key).await?
        {
            return self.download_for_job(existing_job).await;
        }

        // Dedupe already reused an active copy above, so this only rejects new
        // work — otherwise one account could fill every queue slot with tier and
        // codec permutations. 0 = unlimited.
        let max_in_flight = i64::try_from(self.limits.max_in_flight_per_user).unwrap_or(i64::MAX);
        if max_in_flight > 0
            && download::count_in_flight_for_user(&self.pool, &actor.user_id).await?
                >= max_in_flight
        {
            return Err(DownloadServiceError::TooManyActiveDownloads);
        }

        let estimated_bytes = self.admit(&actor.user_id, &item, &rendition, now).await?;
        let expires_at = self.expires_at(now);
        let download_id = DownloadId::new();
        let device_label = self.device_label(actor.device_id.as_ref()).await;
        let new = NewDownload {
            id: download_id.clone(),
            user_id: actor.user_id.clone(),
            media_item_id: item_id.clone(),
            job_id: None,
            device_id: actor.device_id.clone(),
            device_label,
            requested_session_id: actor.session_id.clone(),
            tier_name: rendition.tier.name.to_owned(),
            width: i64::from(rendition.tier.width),
            height: i64::from(rendition.tier.height),
            video_bitrate_kbps: i64::from(rendition.tier.video_bitrate_kbps),
            container: rendition.container.to_owned(),
            video_codec: rendition.video_codec.to_owned(),
            audio_codec: rendition.audio_codec.to_owned(),
            subtitle_track_id: rendition.subtitle_track_id.clone(),
            hdr: rendition.hdr,
            delivered_mode: rendition.delivered_mode.clone(),
            rendition_hash: hash,
            estimated_bytes,
            created_at: now,
            expires_at,
        };

        let queue = self.queue.get().ok_or_else(|| {
            DownloadServiceError::Internal("the download queue is not configured".to_owned())
        })?;
        let mut created = download::insert(self.wa()?, &new).await?;

        let enqueue = queue
            .enqueue(
                crate::services::EnqueueRequest::new(JOB_KIND)
                    .subject(Some(item_id.to_string()))
                    .config(serde_json::json!({ "download_id": download_id.to_string() }))
                    .dedupe_key(Some(dedupe_key))
                    .owner(Some(actor.user_id.clone())),
            )
            .await;

        let job = match enqueue {
            Ok(outcome) if outcome.is_created() => outcome.job().clone(),
            Ok(outcome) => {
                // The dedupe key coalesced with an existing job (another process
                // wrote it). Our row can never become ready because the payload
                // names the winning row, so drop ours and return the real one.
                let _ = download::delete_by_id(self.wa()?, download_id.clone()).await;
                return self.download_for_job(outcome.job().clone()).await;
            }
            Err(error) => {
                // Never leave an orphan preparation row behind.
                let _ = download::delete_by_id(self.wa()?, download_id.clone()).await;
                return Err(error.into());
            }
        };
        if let Err(error) = download::set_job_id(self.wa()?, &download_id, &job.id).await {
            // Unlinked, this row looks like a crash orphan and would be swept
            // while the job still runs.
            let _ = queue.cancel(&job.id, None, true).await;
            let _ = download::delete_by_id(self.wa()?, download_id.clone()).await;
            return Err(DownloadServiceError::DatabaseError(error.to_string()));
        }
        created.job_id = Some(job.id.clone());

        // The queue sets `waiting` inside the same enqueue, after the value it
        // returned, so re-read to report an admission that landed while parked.
        let job = job_store::find_by_id(&self.pool, &job.id)
            .await?
            .unwrap_or(job);
        let view = DownloadWithJob {
            download: created,
            job: Some(job),
        };
        // Outside the lock: a slow subscriber must not delay another request.
        drop(_guard);
        self.announce_view(&view).await;
        Ok(view)
    }

    pub(super) async fn device_label(&self, device_id: Option<&crate::DeviceId>) -> Option<String> {
        let device_id = device_id?;
        mariner_db::models::device::find_by_id(&self.pool, device_id)
            .await
            .ok()
            .flatten()
            .and_then(|device| device.label.or(device.name))
    }
}
