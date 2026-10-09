use super::*;
use mariner_db::models::provider_id::{self, ProviderIdEntity};
use mariner_db::models::tv_season;
use mariner_db::models::tv_show;

/// The show-level search anchor for an episode.
///
/// A subtitle provider searches a *series* — show title, show year, season and
/// episode, plus the show's remote ids. Searching with the bare episode title
/// (what the episode's own metadata row carries) starves results, so episodes
/// are always resolved up to their show before a provider query is built.
struct EpisodeAnchor {
    show_title: String,
    show_year: Option<i64>,
    season_number: i64,
    imdb_id: Option<String>,
    tmdb_id: Option<String>,
}

impl SubtitleService {
    /// Search the configured subtitle providers for an item.
    ///
    /// Movies search on their own remote ids (IMDb/TMDb) with a title/year
    /// fallback. Episodes search on their **show's** anchor — show title/year,
    /// season/episode, and the show's remote ids — never the bare episode
    /// title. The file hash is not sent — it is a strict provider-side filter
    /// and starves results. Candidates are returned best-match first (download
    /// count desc).
    pub async fn search(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<Vec<mariner_providers::subtitles::SubtitleCandidate>, SubtitleServiceError> {
        let gateway = self
            .gateway
            .as_ref()
            .ok_or(SubtitleServiceError::DownloadDisabled)?;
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

        let mut query = mariner_providers::subtitles::SubtitleQuery {
            languages: self.download_languages.clone(),
            ..Default::default()
        };
        if let Some(anchor) = self.episode_anchor(&item).await? {
            query.title = Some(anchor.show_title);
            query.year = anchor.show_year;
            query.season = Some(anchor.season_number);
            query.episode = item.episode_number;
            query.imdb_id = anchor.imdb_id;
            query.tmdb_id = anchor.tmdb_id;
        } else {
            let (imdb_id, tmdb_id) = self
                .remote_ids(ProviderIdEntity::Movie, &item_id.to_string())
                .await;
            query.imdb_id = imdb_id;
            query.tmdb_id = tmdb_id;
            if let Ok(Some(metadata)) =
                mariner_db::models::media_metadata::find_optional_by_media_item_id(
                    &self.pool,
                    item_id.clone(),
                )
                .await
            {
                query.title = Some(metadata.title.clone());
                query.year = metadata.year;
            }
        }

        let mut candidates = gateway.search(&query).await?;
        candidates.sort_by_key(|c| std::cmp::Reverse(c.downloads.unwrap_or(-1)));
        Ok(candidates)
    }

    /// Resolve an episode item up to its show anchor (season → show +
    /// the show's remote ids). Returns `None` for non-episodes and for
    /// episodes whose season/show row is missing.
    async fn episode_anchor(
        &self,
        item: &media_item::MediaItem,
    ) -> Result<Option<EpisodeAnchor>, SubtitleServiceError> {
        let Some(season_id) = item.season_id.clone() else {
            return Ok(None);
        };
        let season = match tv_season::find_by_id(&self.pool, season_id).await {
            Ok(season) => season,
            Err(ModelError::TvSeasonNotFound(_)) => return Ok(None),
            Err(e) => return Err(SubtitleServiceError::from(e)),
        };
        let show = match tv_show::find_by_id(&self.pool, season.show_id.clone()).await {
            Ok(show) => show,
            Err(ModelError::TvShowNotFound(_)) => return Ok(None),
            Err(e) => return Err(SubtitleServiceError::from(e)),
        };
        let (imdb_id, tmdb_id) = self
            .remote_ids(ProviderIdEntity::Show, &season.show_id.to_string())
            .await;
        Ok(Some(EpisodeAnchor {
            show_title: show.title,
            show_year: show.year,
            season_number: season.season_number,
            imdb_id,
            tmdb_id,
        }))
    }

    /// Resolve an entity's IMDb/TMDb ids from the `provider_ids` registry.
    /// Callers pass [`ProviderIdEntity::Movie`] for movies and
    /// [`ProviderIdEntity::Show`] for a series (an episode searches with the
    /// show's ids, not its own).
    async fn remote_ids(
        &self,
        entity: ProviderIdEntity,
        entity_id: &str,
    ) -> (Option<String>, Option<String>) {
        let mut imdb = None;
        let mut tmdb = None;
        let Ok(rows) = provider_id::find_ids_for_entity(&self.pool, entity, entity_id).await else {
            return (None, None);
        };
        for row in rows {
            match row.provider.as_str() {
                "imdb" if imdb.is_none() => imdb = strip_imdb(&row.provider_key),
                "tmdb" if tmdb.is_none() => tmdb = strip_tmdb(&row.provider_key),
                _ => {}
            }
        }
        (imdb, tmdb)
    }

    /// Download a candidate and store it as a `downloaded` track.
    pub async fn download(
        &self,
        item_id: ItemId,
        candidate: &mariner_providers::subtitles::SubtitleCandidate,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<Subtitle, SubtitleServiceError> {
        let gateway = self
            .gateway
            .as_ref()
            .ok_or(SubtitleServiceError::DownloadDisabled)?;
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

        // Bound provider fetches per item — a client-supplied candidate must
        // not fill the cache or exhaust the shared provider quota unboundedly.
        let downloaded = subtitle::count_downloaded_by_item(&self.pool, item_id.clone()).await?;
        if downloaded >= MAX_DOWNLOADED_SUBTITLES_PER_ITEM {
            return Err(SubtitleServiceError::DownloadQuotaExceeded);
        }

        let bytes = gateway.download(candidate).await?;
        if bytes.is_empty() {
            return Err(SubtitleServiceError::DownloadFailed("empty payload".into()));
        }
        let format = sniff_format(&bytes);
        let ext = match format {
            SubtitleFormat::Srt => "srt",
            SubtitleFormat::Ass => "ass",
            SubtitleFormat::Vtt => "vtt",
            SubtitleFormat::Unsupported => {
                return Err(SubtitleServiceError::DownloadFailed(
                    "unrecognized subtitle format".into(),
                ))
            }
        };

        let safe_id = sanitize_download_id(&candidate.provider_file_id);
        let safe_provider = sanitize_download_id(&candidate.provider);
        self.create_cache_dir(item_id.clone()).await?;
        let output = self
            .cache_dir
            .join(item_id.to_string())
            .join(format!("downloaded-{safe_provider}-{safe_id}.{ext}"));
        tokio::fs::write(&output, &bytes)
            .await
            .map_err(|e| SubtitleServiceError::IoError(e.to_string()))?;

        let now = crate::util::now_secs()?;
        subtitle::insert_or_ignore(
            self.wa()?,
            &NewSubtitle {
                media_item_id: item_id.clone(),
                language: candidate.language.clone(),
                title: candidate
                    .release_name
                    .clone()
                    .or_else(|| candidate.title.clone()),
                format: format_label(format, None),
                source: SubtitleSource::Downloaded,
                forced: candidate.forced,
                is_default: false,
                hearing_impaired: candidate.hearing_impaired,
                track_index: None,
                file_path: Some(output.to_string_lossy().into_owned()),
                converted_path: None,
                provider: Some(candidate.provider.clone()),
                provider_file_id: Some(candidate.provider_file_id.clone()),
                created_at: now,
                updated_at: now,
            },
        )
        .await?;

        let rows = subtitle::find_by_media_item_id(&self.pool, item_id).await?;
        rows.into_iter()
            .find(|r| {
                r.provider.as_deref() == Some(candidate.provider.as_str())
                    && r.provider_file_id.as_deref() == Some(candidate.provider_file_id.as_str())
            })
            .ok_or_else(|| {
                SubtitleServiceError::Internal("downloaded subtitle row not found".into())
            })
    }

    /// Fetch a provider candidate as WebVTT **without** storing it — the
    /// item-detail preview. SRT/ASS payloads are converted natively.
    pub async fn preview(
        &self,
        item_id: ItemId,
        candidate: &mariner_providers::subtitles::SubtitleCandidate,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<Vec<u8>, SubtitleServiceError> {
        let gateway = self
            .gateway
            .as_ref()
            .ok_or(SubtitleServiceError::DownloadDisabled)?;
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

        let bytes = gateway.download(candidate).await?;
        if bytes.is_empty() {
            return Err(SubtitleServiceError::DownloadFailed("empty payload".into()));
        }
        let format = sniff_format(&bytes);
        match format {
            SubtitleFormat::Vtt => Ok(bytes),
            SubtitleFormat::Srt | SubtitleFormat::Ass => {
                // Decode + parse (potentially 10 MiB) off the async worker.
                tokio::task::spawn_blocking(move || {
                    let text = String::from_utf8_lossy(&bytes);
                    mariner_subtitles::to_webvtt(format, &text).map(String::into_bytes)
                })
                .await
                .map_err(|e| SubtitleServiceError::Internal(e.to_string()))?
                .map_err(|e| SubtitleServiceError::DownloadFailed(e.to_string()))
            }
            SubtitleFormat::Unsupported => Err(SubtitleServiceError::DownloadFailed(
                "unrecognized subtitle format".into(),
            )),
        }
    }

    /// Delete a provider-**downloaded** subtitle track (its row and cached
    /// file). Embedded streams and sidecar files are owned by the probe/scanner
    /// and are rejected — removing those rows would just make discovery
    /// recreate them.
    pub async fn delete(
        &self,
        item_id: ItemId,
        track_id: SubtitleId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<(), SubtitleServiceError> {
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

        let track = subtitle::find_by_id_and_item(&self.pool, track_id.clone(), item_id.clone())
            .await?
            .ok_or_else(|| SubtitleServiceError::TrackNotFound(track_id.to_string()))?;
        if track.source != SubtitleSource::Downloaded {
            return Err(SubtitleServiceError::NotDeletable(
                track.source.as_str().to_owned(),
            ));
        }

        // Remove the cached source and any converted WebVTT (best-effort).
        for path in [track.file_path.as_deref(), track.converted_path.as_deref()]
            .into_iter()
            .flatten()
        {
            let _ = tokio::fs::remove_file(path).await;
        }
        subtitle::delete(self.wa()?, track_id, item_id).await?;
        Ok(())
    }
}
