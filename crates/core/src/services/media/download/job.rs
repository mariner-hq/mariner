//! `download_transcode` job handler: materialize one prepared copy.
//!
//! Writes `{id}.part.{ext}` and renames on success, so a partial artifact is
//! never servable. A process kill is covered by the retention sweep.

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
use mariner_media::color::ColorPlan;
use mariner_media::transcode::{
    DownloadTranscodeSpec, DownloadVideoEncoder, TranscodeError, TranscodeProgress,
};
use std::path::PathBuf;
use tokio::sync::mpsc;

impl DownloadService {
    /// Execute one prepared copy. Every final exit publishes an owner-scoped
    /// `download.updated` hint: `ready` at the rename, `failed`/`cancelled` after
    /// an error, `preparing` before the first encode tick.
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
            // A crash between enqueue and the link leaves the row unlinked; repair
            // it first so retention never treats it as an orphan.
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
            // The owner's live hint only — the queue records the verdict.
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
            // Stable reason to the owner; the path goes to the log only.
            tracing::warn!(
                download_id = %download_id,
                path = %item.path,
                "download: source file is missing"
            );
            return Err(JobError::new("the source file is no longer available"));
        }

        // Encode exactly what was hashed and admitted at request time: the row is
        // the snapshot, even if the ladder has changed since.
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
        // Resolve the source probe before the color plan/encoder suffix so a
        // 10-bit HDR copy uploads P010 and an SDR copy tone-maps.
        let tech =
            technical_info::find_optional_by_media_item_id(&self.pool, row.media_item_id.clone())
                .await
                .map_err(|e| internal_error("load technical info", e))?;
        let high_bit_depth = tech.as_ref().is_some_and(|info| {
            mariner_types::is_high_bit_depth_pix_fmt(info.video_pix_fmt.as_deref())
                || mariner_types::is_hdr_transfer(info.color_transfer.as_deref())
                || info.dolby_vision_profile.is_some()
        });
        let codec_supports_10bit = matches!(row.video_codec.as_str(), "hevc" | "av1");
        let hardware_ten_bit = self
            .encoders
            .get(&row.video_codec)
            .is_some_and(|encoder| encoder.ten_bit_capable());
        let software_available = if hardware_ten_bit || !codec_supports_10bit {
            true
        } else {
            mariner_media::transcode::encoder_available(&row.video_codec).await
        };
        let ten_bit_possible =
            row.hdr && codec_supports_10bit && (hardware_ten_bit || software_available);
        let color_plan = ColorPlan::for_source(
            self.tonemap_enabled,
            row.hdr,
            ten_bit_possible && self.tonemap_enabled,
            tech.as_ref().and_then(|t| t.color_transfer.as_deref()),
            tech.as_ref().and_then(|t| t.color_primaries.as_deref()),
            tech.as_ref().and_then(|t| t.color_space.as_deref()),
            tech.as_ref().and_then(|t| t.color_range.as_deref()),
            high_bit_depth,
            tech.as_ref().and_then(|t| t.dolby_vision_profile),
        );
        if color_plan.tone_maps() && !self.tonemap_filters_available {
            return Err(JobError::new(
                "tone mapping is unavailable: ffmpeg is missing the zscale/tonemap filters",
            ));
        }
        // The GPU encoder resolved at boot; a codec it lacks (or one that only
        // failed the 10-bit probe for an HDR copy) falls back to software.
        const NO_FLAGS: &[String] = &[];
        let hardware_ok = self
            .encoders
            .get(&row.video_codec)
            .filter(|resolved| !color_plan.is_ten_bit() || resolved.ten_bit_capable());
        let encoder = match hardware_ok {
            Some(resolved) => DownloadVideoEncoder {
                name: resolved.name,
                input_flags: &resolved.input_flags,
                flags: &resolved.flags,
                filter_suffix: resolved.filter_suffix_for(color_plan.is_ten_bit()),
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
            color: &color_plan,
        };

        let burn_in = match &row.subtitle_track_id {
            Some(track_id) => Some(
                self.resolve_burn_in(row.media_item_id.clone(), track_id.clone())
                    .await
                    .map_err(|e| internal_error("resolve subtitle burn-in", e))?,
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

        // The job's stop signal: the media layer hands it to ffmpeg, which stops
        // the child with a bounded SIGTERM→SIGKILL and reaps it.
        let cancel = ctx.cancel.cancellation_token();
        let mut used_hardware = encoder.hardware;
        // Flip the owner's view to preparing without waiting for the first tick.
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
                burn_in.as_ref(),
                total_us,
                &cancel,
            )
            .await;
        // A hardware encode that fails on a real file retries in software once. The
        // boot probe already filtered codec/device mismatches, so this covers
        // per-file failures (surfaces, profiles, driver hiccups); with no software
        // encoder the original error survives.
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
                            burn_in.as_ref(),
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
            // The row was deleted or expired during the encode — don't leave the
            // artifact behind.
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
    // A parameter object would only wrap these same fields.
    #[allow(clippy::too_many_arguments)]
    async fn transcode_attempt(
        &self,
        progress: &crate::services::ProgressReporter,
        owner: &UserId,
        download_id: &crate::DownloadId,
        source: &std::path::Path,
        temp: &std::path::Path,
        spec: &DownloadTranscodeSpec<'_>,
        burn_in: Option<&mariner_media::transcode::DownloadBurnIn>,
        total_us: Option<i64>,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<i64, TranscodeError> {
        let (progress_tx, mut progress_rx) = mpsc::channel::<TranscodeProgress>(8);
        let reporter = progress.clone();
        // The live hint rides the progress ticks, coalesced to 1/s so it never
        // adds a second high-frequency source.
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
                        // Media µs per wall-clock second — a realtime multiplier.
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
                // Dropping a tick under backpressure is fine — the next one is
                // a few hundred milliseconds away.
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

/// `jobs.error` is copied into `DownloadResponse.error`, so it must never carry
/// database text or filesystem paths — those go to the log only.
fn internal_error(step: &'static str, error: impl std::fmt::Display) -> JobError {
    tracing::warn!(step, error = %error, "download: prepared-copy failure");
    JobError::new(PREPARE_FAILED)
}

/// `jobs.error` is rendered in the UI for the owner, so it must not carry server
/// paths or encoder diagnostics; the detailed stderr goes to the log.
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
            // The queue records the verdict; this text is a row placeholder.
            tracing::info!("download: copy cancelled");
            "the copy was cancelled".to_owned()
        }
        // `#[non_exhaustive]`: a future variant is just another failure.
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
