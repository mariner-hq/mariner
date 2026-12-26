//! An individual linked episode is resolved by its parent, never by filename.
use super::*;
use mariner_db::write_actor::{CheckedEpisode, ShowEpisodeRef};

impl EnrichmentService {
    pub(super) async fn enrich_linked_episode(
        &self,
        item: &media_item::MediaItemWithLibrary,
        season_id: &crate::SeasonId,
    ) -> Result<u64, EnrichmentError> {
        let season = tv_season::find_by_id(self.pool(), season_id.clone()).await?;
        let writer = self.write_actor_handle();
        let ticket = writer.match_ticket(season.show_id.as_str()).await;
        let show = tv_show::find_by_id(self.pool(), season.show_id.clone()).await?;
        if show.provider.as_deref() == Some("nfo")
            || service::sidecar(&item.path).await?.is_some()
            || media_metadata::find_optional_by_media_item_id(self.pool(), item.id.clone())
                .await?
                .is_some_and(|row| row.provider.as_deref() == Some("nfo"))
        {
            return Ok(0);
        }
        let (Some(provider), Some(key), Some(number)) =
            (show.provider, show.provider_id, item.episode_number)
        else {
            return Err(EnrichmentError::InvalidRequest(
                "Apply the match on the show first.".into(),
            ));
        };
        let language = self.resolved_library_language(&item.library_id).await;
        let metadata = self
            .gateway()
            .fetch_provider_details_with_language(&provider, &key, &LibraryType::Tv, &language)
            .await?;
        if metadata.provider != provider || metadata.provider_id != key {
            return Err(EnrichmentError::InvalidRequest(
                "The provider returned a different show.".into(),
            ));
        }
        let Some((season_index, parent)) = metadata
            .seasons
            .iter()
            .enumerate()
            .find(|(_, s)| s.season_number == season.season_number)
        else {
            return Ok(0);
        };
        let Some(episode_index) = parent
            .episodes
            .iter()
            .position(|ep| ep.season_number == season.season_number && ep.episode_number == number)
        else {
            return Ok(0);
        };
        let _lease = ticket.commit().await?;
        if service::sidecar(&item.path).await?.is_some() {
            return Ok(0);
        }
        let checked = CheckedEpisode {
            // The queued command owns its path until the actor checks it.
            path: item.path.clone(),
            season_id: Some(season_id.clone()),
            number: Some(number),
            protected: false,
        };
        let (reply, result) = oneshot::channel();
        writer
            .send_low(WriteCommand::EnrichShowEpisodes {
                show_id: season.show_id,
                library_id: item.library_id.clone(),
                metadata: Arc::new(metadata),
                episodes: vec![ShowEpisodeRef {
                    season_index,
                    episode_index,
                }],
                checked: Some(Arc::new(HashMap::from([(item.id.clone(), checked)]))),
                refresh: false,
                reply,
            })
            .await
            .map_err(show_write_error)?;
        let written = result
            .await
            .map_err(|_| ModelError::WriteUnavailable("write actor disconnected".into()))?
            .map_err(show_write_error)?;
        if written > 0 {
            self.event_bus()
                .publish(&ItemMetadataUpdated {
                    item_id: item.id.clone(),
                    provider,
                })
                .await;
        }
        Ok(written)
    }
}
