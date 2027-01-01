use super::*;
use crate::events::{DownloadProgress, DownloadUpdated};
use crate::{DownloadId, UserId};
use mariner_db::models::download::Download;

impl DownloadService {
    // Live hints (owner-scoped SSE)

    /// The audience is the row's owner, so a download never reaches another
    /// account. Best-effort: a download must never depend on realtime delivery.
    pub(super) async fn announce(&self, event: DownloadUpdated) {
        if let Some(events) = &self.events {
            events.publish(&event).await;
        }
    }

    /// Used after a caller-driven transition (cancel/retry) and after admission.
    /// It always reflects the row + job, so it can never disagree with the next
    /// REST snapshot.
    pub async fn announce_view(&self, view: &DownloadWithJob) {
        self.announce(Self::event_for(view)).await;
    }

    pub(super) fn event_for(view: &DownloadWithJob) -> DownloadUpdated {
        let DownloadWithJob { download, job } = view;
        let status = status_of(download, job.as_ref());
        DownloadUpdated {
            owner: download.user_id.clone(),
            download_id: download.id.clone(),
            status: status.as_str().to_owned(),
            progress: job.as_ref().and_then(|job| {
                job.progress_done.map(|done| {
                    DownloadProgress::new(
                        done,
                        job.progress_total,
                        job.progress_unit
                            .map(|unit| unit.as_str())
                            .unwrap_or("percent"),
                        job.progress_rate,
                    )
                })
            }),
            waiting_reason: job
                .as_ref()
                .and_then(|job| job.waiting_reason)
                .map(|reason| reason.as_str().to_owned()),
            file_size: download.file_size,
            error: job.as_ref().and_then(|job| job.error.clone()),
        }
    }

    /// For transitions the rows cannot express: `preparing` before the first
    /// persisted tick, or `ready` with the final artifact size.
    pub(super) async fn announce_state(
        &self,
        owner: &UserId,
        download_id: &DownloadId,
        status: DownloadStatus,
        progress: Option<DownloadProgress>,
        file_size: Option<i64>,
        error: Option<String>,
    ) {
        self.announce(DownloadUpdated {
            owner: owner.clone(),
            download_id: download_id.clone(),
            status: status.as_str().to_owned(),
            progress,
            waiting_reason: None,
            file_size,
            error,
        })
        .await;
    }

    /// The vocabulary has no `removed` status, so `cancelled` marks "the row is
    /// gone"; the client refetches the list to confirm.
    pub(super) async fn announce_removed(&self, row: &Download) {
        self.transfers.retire_prepared(&row.id).await;
        self.announce_state(
            &row.user_id,
            &row.id,
            DownloadStatus::Cancelled,
            None,
            None,
            None,
        )
        .await;
    }
}
