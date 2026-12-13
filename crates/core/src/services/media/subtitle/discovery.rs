use super::*;
use crate::services::probe_state::on_demand_probe_allowed;

/// A sidecar file discovered next to a media file.
#[derive(Debug, Clone)]
struct DiscoveredSidecar {
    path: PathBuf,
    language: Option<String>,
    /// Lowercased extension without the dot ("srt"/"ass"/"vtt").
    extension: String,
    forced: bool,
}

impl SubtitleService {
    /// List the tracks for an item, running discovery (ffprobe plus a sidecar
    /// scan) on the first request and reading the persisted rows after that. An
    /// embedded discovery failure degrades to sidecar-only (warned, not failed)
    /// because the file may be unprobeable while its sidecars still serve.
    ///
    /// A missing item, an ungranted one and a restricted one all surface as not
    /// found; `viewer` is `None` for guest share tokens, which their token scope
    /// already authorizes.
    pub async fn list(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<Vec<Subtitle>, SubtitleServiceError> {
        let item = self
            .authorize_present_item(&item_id, restriction, viewer)
            .await?;

        // Serialize first-request discovery: without the lock, concurrent list
        // calls for an undiscovered item all see "no rows" and each spawn its own
        // ffprobe. `INSERT OR IGNORE` dedupes rows, but the expensive subprocess
        // work must run exactly once. Discovered items pass uncontended.
        let _discovery = self.acquire_discovery_lock(item_id.clone()).await;

        let existing = subtitle::find_by_media_item_id(&self.pool, item_id.clone()).await?;
        let has_embedded = existing
            .iter()
            .any(|s| s.source == SubtitleSource::Embedded);
        let has_external = existing
            .iter()
            .any(|s| s.source == SubtitleSource::External);
        let probed = mariner_db::models::technical_info::find_optional_by_media_item_id(
            &self.pool,
            item_id.clone(),
        )
        .await
        .map_err(SubtitleServiceError::from)?
        .is_some();

        // Embedded tracks are owned by the probe write path; use the injected
        // runner only when the item is unprobed and has no embedded rows yet.
        let mut embedded = Vec::new();
        if !probed && !has_embedded {
            if let Some(probe) = &self.probe {
                let state = mariner_db::models::probe_state::find_by_media_item_id(
                    &self.pool,
                    item_id.clone(),
                )
                .await
                .map_err(SubtitleServiceError::from)?;
                if on_demand_probe_allowed(state.as_ref(), item.mtime, item.size) {
                    probe
                        .enqueue_probes(vec![crate::services::ProbeInput {
                            library_id: item.library_id.clone(),
                            item_id: item_id.clone(),
                            path: item.path.clone(),
                            mtime: item.mtime,
                            size: item.size,
                        }])
                        .await;
                }
            } else {
                embedded = match self.runner.discover_embedded(Path::new(&item.path)).await {
                    Ok(streams) => streams,
                    Err(e) => {
                        tracing::warn!(
                            item_id = %item_id,
                            path = %item.path,
                            error = %e,
                            "embedded subtitle discovery failed — sidecars only"
                        );
                        Vec::new()
                    }
                };
            }
        }

        // Sidecars: one cheap directory scan until any external row exists.
        let sidecars = if has_external {
            Vec::new()
        } else {
            Self::discover_sidecars(Path::new(&item.path)).await
        };

        if embedded.is_empty() && sidecars.is_empty() {
            let rows = subtitle::find_by_media_item_id(&self.pool, item_id.clone()).await?;
            self.spawn_warm(item_id, item.path.clone(), rows.clone());
            return Ok(rows);
        }

        let now = crate::util::now_secs()?;

        for stream in embedded {
            let format = stream
                .codec
                .as_deref()
                .map(format_from_codec)
                .unwrap_or(SubtitleFormat::Unsupported);
            subtitle::insert_or_ignore(
                self.wa()?,
                &NewSubtitle {
                    media_item_id: item_id.clone(),
                    language: stream.language,
                    title: stream.title,
                    format: format_label(format, stream.codec.as_deref()),
                    source: SubtitleSource::Embedded,
                    forced: stream.forced,
                    is_default: stream.is_default,
                    hearing_impaired: stream.hearing_impaired,
                    track_index: Some(stream.track_index),
                    file_path: None,
                    converted_path: None,
                    provider: None,
                    provider_file_id: None,
                    created_at: now,
                    updated_at: now,
                },
            )
            .await?;
        }

        for sidecar in sidecars {
            let format = format_from_extension(&sidecar.extension);
            subtitle::insert_or_ignore(
                self.wa()?,
                &NewSubtitle {
                    media_item_id: item_id.clone(),
                    language: sidecar.language,
                    title: None,
                    format: format_label(format, Some(&sidecar.extension)),
                    source: SubtitleSource::External,
                    forced: sidecar.forced,
                    is_default: false,
                    hearing_impaired: false,
                    track_index: None,
                    file_path: Some(sidecar.path.to_string_lossy().into_owned()),
                    converted_path: None,
                    provider: None,
                    provider_file_id: None,
                    created_at: now,
                    updated_at: now,
                },
            )
            .await?;
        }

        let rows = subtitle::find_by_media_item_id(&self.pool, item_id.clone()).await?;
        self.spawn_warm(item_id, item.path.clone(), rows.clone());
        Ok(rows)
    }

    /// Sidecars match the media filename by exact or language-suffixed stem.
    /// Unreadable directories and entries degrade to "no sidecars" (warned, never
    /// failed) — a sidecar scan must not break the listing.
    async fn discover_sidecars(media_path: &Path) -> Vec<DiscoveredSidecar> {
        let Some(dir) = media_path.parent() else {
            tracing::warn!(path = %media_path.display(), "media file has no parent directory — skipping sidecar discovery");
            return Vec::new();
        };
        let Some(media_stem) = media_path.file_stem().and_then(|s| s.to_str()) else {
            return Vec::new();
        };

        let mut entries = match tokio::fs::read_dir(dir).await {
            Ok(entries) => entries,
            Err(e) => {
                tracing::warn!(dir = %dir.display(), error = %e, "sidecar discovery: cannot read media directory");
                return Vec::new();
            }
        };

        let mut out = Vec::new();
        loop {
            let entry = match entries.next_entry().await {
                Ok(Some(entry)) => entry,
                Ok(None) => break,
                Err(e) => {
                    tracing::warn!(dir = %dir.display(), error = %e, "sidecar discovery: entry read failed");
                    break;
                }
            };
            let path = entry.path();
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            let ext = ext.to_ascii_lowercase();
            if !matches!(ext.as_str(), "srt" | "ass" | "vtt") {
                continue;
            }
            if !path.is_file() {
                continue;
            }
            let Some(file_stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some((language, forced)) = match_sidecar_stem(media_stem, file_stem) else {
                continue;
            };
            out.push(DiscoveredSidecar {
                path,
                language,
                extension: ext,
                forced,
            });
        }

        // Deterministic listing order (read_dir order is filesystem-dependent).
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    /// The outer std `Mutex` guards the map and is never held across an await;
    /// the inner tokio lock is held across the whole discovery and insert. A
    /// poisoned outer lock is recovered rather than panicking.
    ///
    /// Entries are never pruned — pruning would let a fresh caller create a second
    /// lock while a discovery is in flight.
    async fn acquire_discovery_lock(&self, item_id: ItemId) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut map = self
                .discovery_locks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            map.entry(item_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        lock.lock_owned().await
    }
}
