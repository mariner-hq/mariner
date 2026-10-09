use super::*;

impl SubtitleService {
    /// Resolve the servable WebVTT file for a subtitle track, extracting and
    /// converting on demand — both cached, so a second request reuses the
    /// files from the first.
    ///
    /// - Embedded track, not yet extracted → ffmpeg extracts to a standalone
    ///   native-format file under the cache dir (recorded in `file_path`).
    /// - SRT/ASS source → ffmpeg converts to WebVTT under the cache dir
    ///   (recorded in `converted_path`). Native-VTT sources skip conversion
    ///   entirely — ffmpeg is never invoked for them.
    /// - Unsupported formats (bitmap subs like `hdmv_pgs_subtitle`) are
    ///   listed at discovery but rejected here with
    ///   [`SubtitleServiceError::UnsupportedFormat`].
    ///   A `restriction` reports restricted items as not found. `viewer`/`is_admin`
    ///   enforce the grants model (see [`Self::list`]).
    pub async fn serve(
        &self,
        item_id: ItemId,
        track_id: SubtitleId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<ServedSubtitle, SubtitleServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &item.library_id)
                .await
                .map_err(|e| SubtitleServiceError::Internal(e.to_string()))?
            {
                return Err(SubtitleServiceError::ItemNotFound(item_id.to_string()));
            }
        }
        if item.missing_since.is_some() {
            return Err(SubtitleServiceError::FileMissing(item_id.to_string()));
        }

        let track = subtitle::find_by_id_and_item(&self.pool, track_id.clone(), item_id.clone())
            .await?
            .ok_or_else(|| SubtitleServiceError::TrackNotFound(track_id.to_string()))?;

        let format = format_from_string(&track.format);
        if format == SubtitleFormat::Unsupported {
            return Err(SubtitleServiceError::UnsupportedFormat(track.format));
        }

        // Embedded tracks materialize directly to WebVTT in one ffmpeg pass.
        if track.source == SubtitleSource::Embedded {
            if let Some(cached) = &track.converted_path {
                return Ok(ServedSubtitle {
                    path: PathBuf::from(cached),
                });
            }
            // Serialize against the background warmer: without this, both can
            // write the same deterministic `.vtt` and the API may read a
            // half-written file.
            let _track_lock = self.acquire_track_lock(&track.id).await;
            if let Some(cached) =
                subtitle::find_by_id_and_item(&self.pool, track.id.clone(), item_id.clone())
                    .await?
                    .and_then(|fresh| fresh.converted_path)
            {
                return Ok(ServedSubtitle {
                    path: PathBuf::from(cached),
                });
            }
            let track_index = track.track_index.ok_or_else(|| {
                SubtitleServiceError::Internal(format!(
                    "embedded subtitle track {track_id} has no track index"
                ))
            })?;
            let output = self.convert_path(item_id.clone(), track.id.clone());
            self.create_cache_dir(item_id.clone()).await?;
            let _permit = self.acquire_job().await?;
            self.runner
                .extract_to_vtt(Path::new(&item.path), track_index, &output)
                .await?;
            subtitle::mark_converted(self.wa()?, track.id.clone(), &output.to_string_lossy())
                .await?;
            return Ok(ServedSubtitle { path: output });
        }

        // External / downloaded: the stored file is the source.
        let source = track.file_path.as_ref().map(PathBuf::from).ok_or_else(|| {
            SubtitleServiceError::Internal(format!("subtitle track {track_id} has no source file"))
        })?;
        if format == SubtitleFormat::Vtt {
            return Ok(ServedSubtitle { path: source });
        }
        match &track.converted_path {
            Some(cached) => Ok(ServedSubtitle {
                path: PathBuf::from(cached),
            }),
            None => {
                // Same per-track serialization as embedded: two concurrent
                // first-serves of one sidecar must not write the same `.vtt`.
                let _track_lock = self.acquire_track_lock(&track.id).await;
                if let Some(cached) =
                    subtitle::find_by_id_and_item(&self.pool, track.id.clone(), item_id.clone())
                        .await?
                        .and_then(|fresh| fresh.converted_path)
                {
                    return Ok(ServedSubtitle {
                        path: PathBuf::from(cached),
                    });
                }
                let output = self.convert_path(item_id.clone(), track.id.clone());
                self.create_cache_dir(item_id).await?;
                // Native text conversion first — no ffmpeg for SRT/ASS files.
                // The parse is CPU-bound; the file read is async, the convert
                // runs on the blocking pool.
                if matches!(format, SubtitleFormat::Srt | SubtitleFormat::Ass) {
                    if let Ok(text) = tokio::fs::read_to_string(&source).await {
                        let converted = tokio::task::spawn_blocking(move || {
                            mariner_subtitles::to_webvtt(format, &text)
                        })
                        .await
                        .map_err(|e| SubtitleServiceError::Internal(e.to_string()))?;
                        if let Ok(vtt) = converted {
                            tokio::fs::write(&output, vtt)
                                .await
                                .map_err(|e| SubtitleServiceError::IoError(e.to_string()))?;
                            subtitle::mark_converted(
                                self.wa()?,
                                track.id.clone(),
                                &output.to_string_lossy(),
                            )
                            .await?;
                            return Ok(ServedSubtitle { path: output });
                        }
                    }
                }
                // Fallback: ffmpeg (container extraction / unusual sources).
                let _permit = self.acquire_job().await?;
                self.runner.convert_to_vtt(&source, &output).await?;
                subtitle::mark_converted(self.wa()?, track.id, &output.to_string_lossy()).await?;
                Ok(ServedSubtitle { path: output })
            }
        }
    }

    /// Materialize a subtitle track as a **native** file for ffmpeg's
    /// `subtitles=` burn-in filter, caching it under the subtitle cache dir.
    ///
    /// Sidecar / downloaded text tracks already have a standalone file and are
    /// returned directly (even `.vtt` — libavformat decodes it). Embedded text
    /// tracks are extracted once to their native format. Bitmap / unsupported
    /// formats are rejected — there is nothing to burn.
    pub(crate) async fn materialize_for_burn(
        &self,
        item_id: ItemId,
        track_id: SubtitleId,
    ) -> Result<PathBuf, SubtitleServiceError> {
        let track = subtitle::find_by_id_and_item(&self.pool, track_id.clone(), item_id.clone())
            .await?
            .ok_or_else(|| SubtitleServiceError::TrackNotFound(track_id.to_string()))?;
        let format = format_from_string(&track.format);
        if format == SubtitleFormat::Unsupported {
            return Err(SubtitleServiceError::UnsupportedFormat(track.format));
        }
        // A sidecar / downloaded track is already a standalone file.
        if let Some(path) = &track.file_path {
            return Ok(PathBuf::from(path));
        }

        // Embedded: extract to a native text file, cached for reuse.
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if item.missing_since.is_some() {
            return Err(SubtitleServiceError::FileMissing(item_id.to_string()));
        }
        let track_index = track.track_index.ok_or_else(|| {
            SubtitleServiceError::Internal(format!(
                "embedded subtitle track {track_id} has no track index"
            ))
        })?;
        let extension = native_extension(format).unwrap_or("vtt");
        let output = self
            .cache_dir
            .join(item_id.to_string())
            .join(format!("{track_id}-native.{extension}"));
        if tokio::fs::try_exists(&output).await.unwrap_or(false) {
            return Ok(output);
        }
        let _track_lock = self.acquire_track_lock(&track.id).await;
        if tokio::fs::try_exists(&output).await.unwrap_or(false) {
            return Ok(output);
        }
        self.create_cache_dir(item_id).await?;
        let _permit = self.acquire_job().await?;
        self.runner
            .extract(Path::new(&item.path), track_index, format, &output)
            .await?;
        Ok(output)
    }

    /// Warm a bounded batch of embedded text tracks that lack a converted
    /// WebVTT file — the background pre-extraction pass. Returns the number of
    /// items queued.
    pub async fn warm_pending(&self, limit: i64) -> Result<usize, SubtitleServiceError> {
        if !self.pre_extract {
            return Ok(0);
        }
        let items = subtitle::find_items_with_unconverted_embedded(&self.pool, limit).await?;
        let count = items.len();
        // One batched query for every item's tracks — not one per item.
        let ids: Vec<ItemId> = items.iter().map(|(item_id, _)| item_id.clone()).collect();
        let mut rows_by_item = subtitle::find_by_media_item_ids(&self.pool, &ids).await?;
        for (item_id, path) in items {
            let rows = rows_by_item.remove(&item_id).unwrap_or_default();
            self.spawn_warm(item_id, path, rows);
        }
        Ok(count)
    }

    /// Warm the WebVTT cache for embedded text tracks that lack a converted
    /// file, in the background. `list` runs before the player serves a track,
    /// so by the time the user picks one the cache is usually ready and the
    /// first play is a cache read instead of a full-file ffmpeg pass.
    ///
    /// Idempotent and cheap once warm: tracks with a `converted_path` are
    /// filtered out before the task is spawned. Bitmap/unsupported formats are
    /// skipped. Bounded by the same job semaphore as `serve`.
    pub(super) fn spawn_warm(&self, item_id: ItemId, item_path: String, tracks: Vec<Subtitle>) {
        if !self.pre_extract {
            return;
        }
        let pending: Vec<(SubtitleId, i64, PathBuf)> = tracks
            .into_iter()
            .filter(|t| {
                t.source == SubtitleSource::Embedded
                    && t.converted_path.is_none()
                    && t.track_index.is_some()
                    && format_from_string(&t.format) != SubtitleFormat::Unsupported
            })
            .map(|t| {
                let path = self.convert_path(item_id.clone(), t.id.clone());
                (t.id, t.track_index.unwrap_or_default(), path)
            })
            .collect();
        if pending.is_empty() {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            for (track_id, track_index, output) in pending {
                // Serialize against `serve`: acquire the per-track lock and
                // re-check so a concurrent serve (or an earlier warm) that
                // already materialized the file is not overwritten.
                let _track_lock = this.acquire_track_lock(&track_id).await;
                if let Ok(Some(fresh)) =
                    subtitle::find_by_id_and_item(&this.pool, track_id.clone(), item_id.clone())
                        .await
                {
                    if fresh.converted_path.is_some() {
                        continue;
                    }
                }
                if this.create_cache_dir(item_id.clone()).await.is_err() {
                    continue;
                }
                let _permit = match this.acquire_job().await {
                    Ok(p) => p,
                    Err(_) => return,
                };
                if this
                    .runner
                    .extract_to_vtt(Path::new(&item_path), track_index, &output)
                    .await
                    .is_err()
                {
                    continue;
                }
                if let Ok(wa) = this.wa() {
                    let _ = subtitle::mark_converted(wa, track_id, &output.to_string_lossy()).await;
                }
            }
        });
    }

    /// The on-disk path for a converted WebVTT file:
    /// `{cache_dir}/{item_id}/{track_id}.vtt`.
    fn convert_path(&self, item_id: ItemId, track_id: SubtitleId) -> PathBuf {
        self.cache_dir
            .join(item_id.to_string())
            .join(format!("{track_id}.vtt"))
    }

    pub(super) async fn create_cache_dir(
        &self,
        item_id: ItemId,
    ) -> Result<(), SubtitleServiceError> {
        tokio::fs::create_dir_all(self.cache_dir.join(item_id.to_string()))
            .await
            .map_err(|e| SubtitleServiceError::IoError(e.to_string()))
    }

    /// Acquire the per-track materialization lock (serve vs background warm).
    async fn acquire_track_lock(&self, track_id: &SubtitleId) -> tokio::sync::MutexGuard<'_, ()> {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        track_id.to_string().hash(&mut hasher);
        let index = (hasher.finish() as usize) % self.track_locks.len();
        self.track_locks[index].lock().await
    }

    async fn acquire_job(&self) -> Result<tokio::sync::OwnedSemaphorePermit, SubtitleServiceError> {
        self.semaphore
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| SubtitleServiceError::Internal("subtitle job semaphore closed".to_owned()))
    }
}
