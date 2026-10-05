use super::*;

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
    /// List every discoverable subtitle track for a media item.
    ///
    /// On the first request for an item this runs discovery (ffprobe for
    /// embedded streams + a directory scan for sidecars) and persists the
    /// rows; later requests read the cached rows. A discovery failure for
    /// embedded streams degrades to sidecar-only (warned, not failed) — the
    /// file may be unprobeable while its sidecars are still servable.
    ///
    /// Rejects items that are not found or marked missing by the scanner. A
    /// `restriction` reports restricted items as not found. `viewer`/`is_admin`
    /// enforce the grants model: an ungranted standard user gets the
    /// same 404 as a missing item (`viewer` is `None` for guest share tokens,
    /// which are authorized by their token scope).
    pub async fn list(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<Vec<Subtitle>, SubtitleServiceError> {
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

        // Serialize first-request discovery per item (see
        // `acquire_discovery_lock`). Without this, concurrent list calls for
        // an undiscovered item would all see "no rows" below and each spawn
        // its own ffprobe + sidecar scan. `INSERT OR IGNORE` would dedupe
        // the rows, but the subprocess work — the expensive part — must run
        // exactly once. Already-discovered items pass through uncontended.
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

        // Embedded tracks are owned by the probe write path (unified table).
        // Fall back to the injected runner only when the item has not been
        // probed and no embedded rows exist yet (tests / probe disabled).
        let mut embedded = Vec::new();
        if !probed && !has_embedded {
            if let Some(probe_pool) = &self.probe_pool {
                probe_pool
                    .enqueue(vec![crate::services::probe::ProbeTask {
                        library_id: item.library_id.clone(),
                        item_id: item_id.clone(),
                        path: item.path.clone(),
                        mtime: item.mtime,
                        generation: 0,
                    }])
                    .await;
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

    /// Scan the media file's parent directory for sidecar subtitle files
    /// matching the media filename (exact stem or a language-suffixed stem).
    ///
    /// Unreadable directories and unreadable entries degrade to "no
    /// sidecars" (warned, never failed) — a sidecar scan must not break the
    /// whole listing.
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

    /// Acquire the per-item discovery lock for `item_id`.
    ///
    /// Entry-locking scheme: the outer std `Mutex` guards a `HashMap` of
    /// per-item tokio `Mutex`es. The outer lock is held only for the
    /// lookup/insert — never across an await — then the inner tokio lock is
    /// held across the whole discovery + insert. A poisoned outer lock is
    /// recovered via `into_inner` rather than panicking (no panics outside
    /// tests).
    ///
    /// Entries are never pruned: bounded by the number of items ever listed
    /// (one small mutex per item — acceptable for a home server), and
    /// pruning would reintroduce a remove-vs-new-entry race where a fresh
    /// caller could create a second lock while a discovery is in flight.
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
