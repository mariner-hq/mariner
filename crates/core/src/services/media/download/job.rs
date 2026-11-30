//! `download_transcode` job handler: materialize one prepared copy.
//!
//! Writes to `{id}.part.{ext}` and renames on success, so a partial artifact is
//! never servable. Cancellation/failure paths unlink the temp file when they
//! can; a process kill is covered by the retention sweep in `cleanup_expired`.

use super::{DownloadService, DownloadStatus};
use crate::ProgressUnit;
use crate::UserId;
use crate::events::DownloadProgress;
use crate::services::{JobContext, JobError, JobOutcome, JobProgressUpdate};
use mariner_db::models::download as download_repo;
use mariner_db::models::download::Download;
use mariner_db::models::job as job_repo;
use mariner_db::models::media_item;
use mariner_db::models::technical_info;
use mariner_media::transcode::{
    DownloadTranscodeSpec, DownloadVideoEncoder, TranscodeError, TranscodeProgress,
};
use std::path::PathBuf;
use tokio::sync::mpsc;

impl DownloadService {
    /// Execute one prepared copy. Returns the job outcome on success.
    ///
    /// Every exit that ends the preparation for good publishes an owner-scoped
    /// `download.updated` hint: `ready` at the rename, `failed`/`cancelled`
    /// after any error, and `preparing` before the first encode tick.
    pub async fn run_job(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        let job_id = ctx
            .job_id()
            .cloned()
            .ok_or_else(|| JobError::new("download job has no queue job id"))?;
        let job = job_repo::find_by_id(&self.pool, &job_id)
            .await
            .map_err(|e| internal_error("load queue job", e))?
            .ok_or_else(|| JobError::new("download job row vanished"))?;
        let download_id: crate::DownloadId = serde_json::from_str::<serde_json::Value>(&job.config)
            .ok()
            .and_then(|config| {
                config
                    .get("download_id")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned)
            })
            .ok_or_else(|| JobError::new("download job payload has no download_id"))?
            .parse()
            .map_err(|e| JobError::new(format!("invalid download_id: {e}")))?;

        let mut row = download_repo::find_by_id(&self.pool, download_id.clone())
            .await
            .map_err(|e| internal_error("load download row", e))?;
        if row.job_id.is_none() {
            // A crash between enqueue and the link leaves the row unlinked;
            // repair it before working so retention never treats it as an
            // orphan.
            if let Some(wa) = self.write_actor.as_ref()
                && download_repo::set_job_id(wa, &download_id, &job_id)
                    .await
                    .unwrap_or(false)
            {
                row.job_id = Some(job_id.clone());
            }
        }
        if row.ready_at.is_some() {
            return Ok(JobOutcome {
                summary: Some("already prepared".to_owned()),
            });
        }

        let result = self.prepare_copy(&ctx, &download_id, &row).await;
        if let Err(error) = &result {
            // The queue records the verdict either way; this is the owner's
            // live hint. A cancelled run reports `cancelled`, not `failed`.
            let status = if ctx.cancel.is_cancelled() {
                DownloadStatus::Cancelled
            } else {
                DownloadStatus::Failed
            };
            self.announce_state(
                &row.user_id,
                &download_id,
                status,
                None,
                None,
                Some(error.to_string()),
            )
            .await;
        }
        result
    }

    /// Materialize the prepared copy for an already-loaded row.
    async fn prepare_copy(
        &self,
        ctx: &JobContext,
        download_id: &crate::DownloadId,
        row: &Download,
    ) -> Result<JobOutcome, JobError> {
        let item = media_item::find_by_id(&self.pool, row.media_item_id.clone())
            .await
            .map_err(|e| internal_error("load media item", e))?;
        let source = PathBuf::from(&item.path);
        if !tokio::fs::try_exists(&source).await.unwrap_or(false) {
            // The owner gets a stable reason; the path stays in the log.
            tracing::warn!(
                download_id = %download_id,
                path = %item.path,
                "download: source file is missing"
            );
            return Err(JobError::new("the source file is no longer available"));
        }

        // Encode exactly what was hashed and admitted at request time. The
        // ladder may have changed since; the row is the snapshot.
        let (Some(width), Some(height), Some(video_bitrate_kbps)) = (
            u32::try_from(row.width).ok().filter(|value| *value > 0),
            u32::try_from(row.height).ok().filter(|value| *value > 0),
            u32::try_from(row.video_bitrate_kbps)
                .ok()
                .filter(|value| *value > 0),
        ) else {
            return Err(JobError::new(format!(
                "download has an invalid rendition snapshot ({}×{} @ {} kbps)",
                row.width, row.height, row.video_bitrate_kbps
            )));
        };
        // The GPU encoder resolved at boot; software is the per-codec fallback
        // when the mechanism has no encoder for it (or the probe rejected it).
        const NO_FLAGS: &[String] = &[];
        let encoder = match self.encoders.get(&row.video_codec) {
            Some(resolved) => DownloadVideoEncoder {
                name: resolved.name,
                input_flags: &resolved.input_flags,
                flags: &resolved.flags,
                filter_suffix: resolved.filter_suffix(),
                hardware: true,
            },
            None => DownloadVideoEncoder {
                name: mariner_media::transcode::video_encoder_for(&row.video_codec)
                    .ok_or_else(|| JobError::new(format!("no encoder for {}", row.video_codec)))?,
                input_flags: NO_FLAGS,
                flags: NO_FLAGS,
                filter_suffix: "",
                hardware: false,
            },
        };
        let spec = DownloadTranscodeSpec {
            width,
            height,
            video_bitrate_kbps,
            container: &row.container,
            video_codec: &row.video_codec,
            audio_codec: &row.audio_codec,
            encoder,
        };

        let burn_in = match &row.subtitle_track_id {
            Some(track_id) => Some(
                self.materialize_burn(row.media_item_id.clone(), track_id.clone())
                    .await
                    .map_err(|e| internal_error("materialize subtitle burn-in", e))?,
            ),
            None => None,
        };

        if let Err(error) = tokio::fs::create_dir_all(&self.cache_dir).await {
            return Err(internal_error("create download cache", error));
        }
        let extension = row.container.as_str();
        let output = self.cache_dir.join(format!("{download_id}.{extension}"));
        let temp = self
            .cache_dir
            .join(format!("{download_id}.part.{extension}"));
        let _ = tokio::fs::remove_file(&temp).await;

        let total_us =
            technical_info::find_optional_by_media_item_id(&self.pool, row.media_item_id.clone())
                .await
                .map_err(|e| internal_error("load technical info", e))?
                .and_then(|info| info.duration_seconds)
                .map(|seconds| (seconds * 1_000_000.0) as i64);

        // The queue's cancel token is the job's stop signal; the media layer
        // hands it to the ffmpeg runner so a shutdown/cancel stops the child
        // with a bounded SIGTERM→SIGKILL and a bounded reap.
        let cancel = ctx.cancel.cancellation_token();
        let mut used_hardware = encoder.hardware;
        // The job is running now: flip the owner's view from queued/waiting to
        // preparing without waiting for the first ffmpeg tick.
        self.announce_state(
            &row.user_id,
            download_id,
            DownloadStatus::Preparing,
            None,
            None,
            None,
        )
        .await;
        let result = self
            .transcode_attempt(
                &ctx.progress,
                &row.user_id,
                download_id,
                &source,
                &temp,
                &spec,
                burn_in.as_deref(),
                total_us,
                &cancel,
            )
            .await;
        // A hardware encode that fails on a real file falls back to software
        // once, mirroring the HLS session fallback. The boot probe already
        // filtered codec/device mismatches; this covers per-file failures
        // (surfaces, profiles, driver hiccups). A missing software encoder
        // leaves the original error intact.
        let result = match result {
            Err(
                error @ (TranscodeError::TranscodeFailed { .. } | TranscodeError::SpawnError(_)),
            ) if encoder.hardware => {
                tracing::warn!(
                    download_id = %download_id,
                    error = %map_transcode_error(error.clone()),
                    "hardware encode failed; retrying this copy in software"
                );
                let _ = tokio::fs::remove_file(&temp).await;
                match mariner_media::transcode::video_encoder_for(&row.video_codec) {
                    Some(name) => {
                        used_hardware = false;
                        let software_spec = DownloadTranscodeSpec {
                            encoder: DownloadVideoEncoder {
                                name,
                                input_flags: NO_FLAGS,
                                flags: NO_FLAGS,
                                filter_suffix: "",
                                hardware: false,
                            },
                            ..spec
                        };
                        self.transcode_attempt(
                            &ctx.progress,
                            &row.user_id,
                            download_id,
                            &source,
                            &temp,
                            &software_spec,
                            burn_in.as_deref(),
                            total_us,
                            &cancel,
                        )
                        .await
                    }
                    None => Err(error),
                }
            }
            other => other,
        };

        let size = match result {
            Ok(size) => size,
            Err(error) => {
                let _ = tokio::fs::remove_file(&temp).await;
                return Err(JobError::new(map_transcode_error(error)));
            }
        };

        let now = super::DownloadService::now();
        if let Err(error) = self.check_completed_size(&row.user_id, size, now).await {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(JobError::new(error.to_string()));
        }

        if let Err(error) = tokio::fs::rename(&temp, &output).await {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(internal_error("finalize the copy", error));
        }

        let expires_at = self.expires_at(now);
        let Some(wa) = self.write_actor.as_ref() else {
            tracing::error!("download: write actor is not configured");
            return Err(JobError::new(PREPARE_FAILED));
        };
        let linked = download_repo::mark_ready(
            wa,
            download_id,
            &output.to_string_lossy(),
            size,
            now,
            expires_at,
        )
        .await
        .map_err(|e| internal_error("record the finished artifact", e))?;
        if !linked {
            // The row was deleted (or expired) while the encode ran; nothing
            // references this artifact, so do not leave it behind.
            let _ = tokio::fs::remove_file(&output).await;
            return Err(JobError::new(
                "the download row was removed while preparing",
            ));
        }

        self.announce_state(
            &row.user_id,
            download_id,
            DownloadStatus::Ready,
            None,
            Some(size),
            None,
        )
        .await;

        Ok(JobOutcome {
            summary: Some(format!(
                "{} MiB{}",
                size / 1_048_576,
                if used_hardware { " · GPU" } else { "" }
            )),
        })
    }
}

impl DownloadService {
    /// One transcode attempt, bridging `-progress` into the job reporter.
    // One attempt's full context (source, temp target, rendition snapshot,
    // optional burn-in, duration, cancel token) — a parameter object here
    // would only wrap the same fields.
    #[allow(clippy::too_many_arguments)]
    async fn transcode_attempt(
        &self,
        progress: &crate::services::ProgressReporter,
        owner: &UserId,
        download_id: &crate::DownloadId,
        source: &std::path::Path,
        temp: &std::path::Path,
        spec: &DownloadTranscodeSpec<'_>,
        burn_in: Option<&std::path::Path>,
        total_us: Option<i64>,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<i64, TranscodeError> {
        let (progress_tx, mut progress_rx) = mpsc::channel::<TranscodeProgress>(8);
        let reporter = progress.clone();
        // The live hint rides the same ticks that feed the persisted progress.
        // It is coalesced to the queue's 1/s write cadence, never a second
        // high-frequency source.
        let events = self.clone();
        let owner = owner.clone();
        let download_id = download_id.clone();
        let progress_task = tokio::spawn(async move {
            let mut last_announce: Option<std::time::Instant> = None;
            while let Some(tick) = progress_rx.recv().await {
                let rate = tick.speed.map(|speed| speed * 1_000_000.0);
                reporter
                    .report(JobProgressUpdate {
                        done: tick.out_time_us,
                        total: total_us,
                        unit: ProgressUnit::Microseconds,
                        // Media microseconds per wall-clock second: a
                        // realtime multiplier (`2.5x`) in progress units.
                        rate,
                    })
                    .await;
                if last_announce.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(1))
                {
                    last_announce = Some(std::time::Instant::now());
                    events
                        .announce_state(
                            &owner,
                            &download_id,
                            DownloadStatus::Preparing,
                            Some(DownloadProgress::new(
                                tick.out_time_us,
                                total_us,
                                ProgressUnit::Microseconds.as_str(),
                                rate,
                            )),
                            None,
                            None,
                        )
                        .await;
                }
            }
        });

        let threads = effective_threads(self.limits.threads);
        let result = mariner_media::transcode::transcode_download_rendition(
            source,
            temp,
            spec,
            burn_in,
            threads,
            cancel,
            |tick| {
                // Dropping a tick under backpressure is fine; the next one
                // arrives in a few hundred milliseconds.
                let _ = progress_tx.try_send(tick);
            },
        )
        .await;
        drop(progress_tx);
        let _ = progress_task.await;
        result
    }
}

/// Resolve the configured thread cap; `0` means "auto".
pub(super) fn effective_threads(configured: u32) -> u32 {
    if configured > 0 {
        return configured;
    }
    let cores = std::thread::available_parallelism()
        .map(|count| u32::try_from(count.get()).unwrap_or(2))
        .unwrap_or(2);
    (cores / 2).clamp(1, 4)
}

/// Owner-visible reason for an internal preparation failure.
const PREPARE_FAILED: &str = "the copy could not be prepared";

/// Log an internal failure and return an opaque error.
///
/// `jobs.error` is copied into `DownloadResponse.error`, so it must never carry
/// database text or filesystem paths. Those go to the log only.
fn internal_error(step: &'static str, error: impl std::fmt::Display) -> JobError {
    tracing::warn!(step, error = %error, "download: prepared-copy failure");
    JobError::new(PREPARE_FAILED)
}

/// Map an ffmpeg failure to a **user-facing** reason.
///
/// `jobs.error` is returned to the download's owner (and rendered in the UI),
/// so it must not carry absolute server paths or encoder diagnostics. The
/// detailed stderr goes to the log (and remains visible to operators there).
fn map_transcode_error(error: TranscodeError) -> String {
    match error {
        TranscodeError::TranscoderNotFound(binary) => {
            tracing::warn!(binary = %binary, "download: ffmpeg is not available");
            "the encoder is not available on this server".to_owned()
        }
        TranscodeError::TranscodeFailed { status, stderr } => {
            tracing::warn!(status = %status, stderr = %stderr, "download: ffmpeg failed");
            "the copy could not be prepared".to_owned()
        }
        TranscodeError::SpawnError(message) => {
            tracing::warn!(error = %message, "download: cannot start ffmpeg");
            "the copy could not be prepared".to_owned()
        }
        TranscodeError::Cancelled => {
            // Shutdown or an explicit cancel: the queue records the verdict,
            // so this text is only a placeholder for the row.
            tracing::info!("download: copy cancelled");
            "the copy was cancelled".to_owned()
        }
        // `TranscodeError` is `#[non_exhaustive]`; treat a future failure
        // variant like any other preparation failure.
        other => {
            tracing::warn!(error = %other, "download: unrecognized transcode failure");
            "the copy could not be prepared".to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_cap_is_bounded() {
        assert_eq!(effective_threads(2), 2);
        let auto = effective_threads(0);
        assert!((1..=4).contains(&auto));
    }

    #[test]
    fn kind_token_is_stable() {
        assert_eq!(super::super::JOB_KIND, "download_transcode");
    }

    #[test]
    fn internal_failures_are_opaque() {
        let error = internal_error(
            "load download row",
            "no such table: media_items at /srv/mariner/mariner.db",
        );
        assert_eq!(error.to_string(), PREPARE_FAILED);
        assert!(!error.to_string().contains("/srv/"));
        assert!(!error.to_string().contains("media_items"));
    }
}
