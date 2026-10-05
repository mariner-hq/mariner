use super::*;

impl SubtitleService {
    /// Search the configured subtitle providers for an item.
    ///
    /// The query prefers authoritative remote ids (IMDb/TMDb from the
    /// `provider_ids` registry) and falls back to title/year. The file hash is
    /// not sent — it is a strict provider-side filter and starves results.
    /// Candidates are returned best-match first (download count desc).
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

        let (imdb_id, tmdb_id) = self.remote_ids(&item_id).await;
        let mut query = mariner_providers::subtitles::SubtitleQuery {
            languages: self.download_languages.clone(),
            imdb_id,
            tmdb_id,
            ..Default::default()
        };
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

        let mut candidates = gateway.search(&query).await?;
        candidates.sort_by_key(|c| std::cmp::Reverse(c.downloads.unwrap_or(-1)));
        Ok(candidates)
    }

    /// Resolve the item's IMDb/TMDb ids from the `provider_ids` registry
    /// (movies and episodes both carry them).
    async fn remote_ids(&self, item_id: &ItemId) -> (Option<String>, Option<String>) {
        use mariner_db::models::provider_id::{self, ProviderIdEntity};
        let id = item_id.to_string();
        let mut imdb = None;
        let mut tmdb = None;
        for entity in [ProviderIdEntity::Movie, ProviderIdEntity::Episode] {
            let Ok(rows) = provider_id::find_ids_for_entity(&self.pool, entity, &id).await else {
                continue;
            };
            for row in rows {
                match row.provider.as_str() {
                    "imdb" if imdb.is_none() => imdb = strip_imdb(&row.provider_key),
                    "tmdb" if tmdb.is_none() => tmdb = strip_tmdb(&row.provider_key),
                    _ => {}
                }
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
}
