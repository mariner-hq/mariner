//! One actor savepoint per explicit correction. No provider or filesystem I/O.
use super::*;
use crate::models::media_item::MediaItemWithLibrary;
use std::collections::HashMap;

tokio::task_local! {
    static DEADLINE: tokio::time::Instant;
}

/// Scope the cooperative limit to this savepoint, including shared association
/// writers. Leave the final fifth for finishing a step and rolling back.
/// The actor's original hard watchdog still covers a stuck SQLite operation.
pub(super) async fn within_budget<T>(
    timeout: Duration,
    operation: impl Future<Output = Result<T, WriteError>>,
) -> Result<T, WriteError> {
    let deadline = tokio::time::Instant::now() + (timeout - timeout / 5);
    DEADLINE
        .scope(deadline, async {
            let value = operation.await?;
            checkpoint()?;
            Ok(value)
        })
        .await
}

/// Call only at safe boundaries, never cancel an in-flight SQLite statement.
pub(super) fn checkpoint() -> Result<(), WriteError> {
    if DEADLINE
        .try_with(|deadline| tokio::time::Instant::now() >= *deadline)
        .unwrap_or(false)
    {
        return Err(ModelError::WriteUnavailable(
            "Metadata replacement exceeded the writer budget; no changes were applied.".into(),
        )
        .into());
    }
    Ok(())
}

fn rejected(message: &str) -> WriteError {
    ModelError::InvalidFieldValue {
        field_name: "provider".into(),
        message: message.into(),
    }
    .into()
}

fn check_owner(owner: Option<&str>) -> Result<(), WriteError> {
    if owner == Some("nfo") {
        return Err(rejected(
            "Local NFO metadata owns this match. Update the NFO first.",
        ));
    }
    Ok(())
}

/// Never guess a provider's unnumbered special from a local S00 slot,
/// a previously identified special, or an extra slot in its own season.
fn check_special(
    metadata: &ProviderMetadata,
    season: i64,
    number: Option<i64>,
    previous: Option<&str>,
    covered: bool,
) -> Result<(), WriteError> {
    let special = previous.is_some_and(|kind| kind == "special" || kind.ends_with("_special"));
    if metadata.seasons.iter().any(|s| {
        !s.unnumbered_special_ids.is_empty()
            && (season == 0
                || number.is_none_or(|n| n <= 0)
                || special
                || (!covered && s.season_number == season))
    }) {
        return Err(rejected(
            "The provider has unnumbered specials. Resolve the ambiguous local special with an NFO before applying.",
        ));
    }
    Ok(())
}

impl WriteActor {
    pub(super) async fn replace_show_match(
        &mut self,
        show_id: &ShowId,
        library_id: &LibraryId,
        metadata: &ProviderMetadata,
        checked: &CheckedEpisodes,
    ) -> Result<EnrichShowFullResult, WriteError> {
        let owner: Option<String> = sqlx::query_scalar!(
            "SELECT provider FROM tv_shows WHERE id = ? AND library_id = ?",
            show_id,
            library_id
        )
        .fetch_optional(&mut self.conn)
        .await?
        .ok_or_else(|| ModelError::TvShowNotFound(show_id.to_string()))?;
        check_owner(owner.as_deref())?;

        let seasons = tv_season::find_by_show_id(&mut self.conn, show_id.clone()).await?;
        checkpoint()?;
        let local = sqlx::query!(
            "SELECT mi.id AS \"id!: ItemId\", mi.path, mi.season_id AS \"season_id?: SeasonId\", \
             mm.provider AS \"provider?: String\", mm.episode_type AS \"episode_type?: String\", ts.season_number AS \"season!: i64\", \
             mi.episode_number AS \"number?: i64\" FROM media_items mi \
             JOIN tv_seasons ts ON ts.id = mi.season_id \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE ts.show_id = ? AND mi.library_id = ?",
            show_id,
            library_id
        )
        .fetch_all(&mut self.conn)
        .await?;
        if local.len() != checked.len()
            || local.iter().any(|row| {
                checked.get(&row.id).is_none_or(|file| {
                    file.path != row.path
                        || file.season_id != row.season_id
                        || file.number != row.number
                })
            })
        {
            return Err(rejected(
                "Show files changed while checking local metadata. Refresh and retry.",
            ));
        }
        let by_slot: HashMap<_, _> = metadata
            .seasons
            .iter()
            .flat_map(|s| &s.episodes)
            .map(|ep| ((ep.season_number, ep.episode_number), ep))
            .collect();
        let local: Vec<_> = local
            .into_iter()
            .filter(|row| row.provider.as_deref() != Some("nfo") && !checked[&row.id].protected)
            .collect();
        for row in &local {
            check_special(
                metadata,
                row.season,
                row.number,
                row.episode_type.as_deref(),
                row.number
                    .is_some_and(|n| by_slot.contains_key(&(row.season, n))),
            )?;
        }

        self.clear_match("show", &[show_id.as_str()]).await?;
        self.clear_match(
            "season",
            &seasons.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        )
        .await?;
        self.clear_match(
            "episode",
            &local.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        )
        .await?;

        let mut result = self
            .execute_enrich_show_start(show_id.clone(), metadata, true)
            .await?;
        let mut matched = Vec::new();
        for row in local {
            checkpoint()?;
            if let Some(ep) = row
                .number
                .and_then(|number| by_slot.get(&(row.season, number)))
                && self.write_episode(&row.id, metadata, ep, true).await?
            {
                matched.push(row.id);
            }
        }
        checkpoint()?;
        self.insert_episode_links(&matched, metadata).await?;
        checkpoint()?;
        result.episodes_written = matched.len() as u64;
        self.execute_enrich_show_finish(show_id.clone(), library_id.clone(), metadata)
            .await?;
        checkpoint()?;
        result.remaining =
            tv_show::show_metadata_gaps_on(&mut self.conn, show_id, tv_show::APPLY_GAPS_PATH_LIMIT)
                .await?;
        Ok(result)
    }

    // Show credits are stored on files. Reconcile people and their localized
    // names once per snapshot rather than once per episode in the transaction.
    async fn insert_episode_links(
        &mut self,
        items: &[ItemId],
        metadata: &ProviderMetadata,
    ) -> Result<(), WriteError> {
        self.insert_genres(items, &metadata.provider, &metadata.genres)
            .await?;
        self.insert_companies(items, &metadata.provider, &metadata.companies)
            .await?;
        self.insert_cast(items, &metadata.provider, &metadata.cast)
            .await?;
        self.insert_crew(items, &metadata.provider, &metadata.crew)
            .await
    }

    pub(super) async fn replace_item_match(
        &mut self,
        item: &MediaItemWithLibrary,
        metadata: &ProviderMetadata,
        parsed: Option<&ParsedFilename>,
        library_type: &LibraryType,
    ) -> Result<(), WriteError> {
        let owner = sqlx::query!(
            "SELECT mm.provider AS \"provider?: String\", mm.episode_type AS \"episode_type?: String\" FROM media_items mi LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE mi.id = ? AND mi.library_id = ? AND mi.path = ? AND mi.season_id IS ? AND mi.episode_number IS ?",
            item.id, item.library_id, item.path, item.season_id, item.episode_number
        ).fetch_optional(&mut self.conn).await?
            .ok_or_else(|| ModelError::MediaItemNotFound(item.id.to_string()))?;
        check_owner(owner.provider.as_deref())?;
        let kind = match library_type {
            LibraryType::Tv => "episode",
            _ => library_type.as_str(),
        };
        if *library_type == LibraryType::Tv {
            // The picker returns series details. Never write the series title
            // or its provider id as the identity of an individual episode.
            let (season, number, provider, key) = if let Some(id) = &item.season_id {
                let parent = sqlx::query!(
                    "SELECT s.season_number, t.provider, t.provider_id \
                    FROM tv_seasons s JOIN tv_shows t ON t.id = s.show_id WHERE s.id = ?",
                    id
                )
                .fetch_one(&mut self.conn)
                .await?;
                (
                    Some(parent.season_number),
                    item.episode_number,
                    parent.provider,
                    parent.provider_id,
                )
            } else {
                let Some(parsed) = parsed.filter(|p| p.episodes.len() == 1) else {
                    return Err(rejected(
                        "Select a single episode file. Multi-episode files cannot be matched individually.",
                    ));
                };
                // Use the exact title key used by write_tv_linkage, under the same writer lock.
                let parent = tv_show::find_by_title_and_library(
                    &mut self.conn,
                    &mariner_types::normalize_name(&parsed.title),
                    item.library_id.clone(),
                )
                .await?;
                let (provider, key) = parent
                    .map(|show| (show.provider, show.provider_id))
                    .unwrap_or_default();
                (
                    parsed.season,
                    parsed.episodes.first().copied(),
                    provider,
                    key,
                )
            };
            if provider.as_deref() != Some(&metadata.provider)
                || key.as_deref() != Some(&metadata.provider_id)
            {
                return Err(rejected(
                    "This episode belongs to another or unmatched series. Apply the match on the show first.",
                ));
            }
            let ep = metadata
                .seasons
                .iter()
                .flat_map(|s| &s.episodes)
                .find(|ep| Some(ep.season_number) == season && Some(ep.episode_number) == number);
            check_special(
                metadata,
                season.unwrap_or_default(),
                number,
                owner.episode_type.as_deref(),
                ep.is_some(),
            )?;
            let ep =
                ep.ok_or_else(|| rejected("The selected series has no matching episode number."))?;
            self.clear_match(kind, &[item.id.as_str()]).await?;
            self.write_episode(&item.id, metadata, ep, true).await?;
            self.insert_episode_links(std::slice::from_ref(&item.id), metadata)
                .await?;
            if item.season_id.is_none()
                && let Some(parsed) = parsed
            {
                self.write_tv_linkage(item.id.clone(), item.library_id.clone(), parsed)
                    .await?;
            }
        } else {
            self.clear_match(kind, &[item.id.as_str()]).await?;
            self.execute_enrich_item_full(item.id.clone(), metadata, library_type, false, true)
                .await?;
            if *library_type == LibraryType::Music {
                sqlx::query!(
                    "UPDATE media_items SET album_id = NULL WHERE id = ?",
                    item.id
                )
                .execute(&mut self.conn)
                .await?;
                if let Some(parsed) = parsed {
                    self.write_music_linkage(item.id.clone(), metadata, parsed)
                        .await?;
                }
            }
        }
        Ok(())
    }

    /// Delete only owner links, never shared taxonomy, people, user edits or
    /// files. Bound the parameter count independently of series length.
    async fn clear_match(&mut self, kind: &str, ids: &[&str]) -> Result<(), WriteError> {
        let statements: &[&str] = match kind {
            "show" => &[
                "DELETE FROM tv_show_images WHERE provider <> 'nfo' AND show_id",
                "DELETE FROM tv_show_trailers WHERE show_id",
            ],
            "season" => &[
                "DELETE FROM tv_season_images WHERE provider <> 'nfo' AND season_id",
                "DELETE FROM tv_season_trailers WHERE season_id",
                "UPDATE tv_seasons SET provider_id=NULL, name=NULL, poster_url=NULL, overview=NULL, \
                 year=NULL, air_date=NULL, image_url=NULL, backdrop_url=NULL WHERE id",
            ],
            _ => &[
                "DELETE FROM media_item_genres WHERE media_item_id",
                "DELETE FROM media_item_cast WHERE media_item_id",
                "DELETE FROM media_item_crew WHERE media_item_id",
                "DELETE FROM media_item_companies WHERE media_item_id",
                "DELETE FROM media_item_trailers WHERE media_item_id",
                "DELETE FROM media_item_images WHERE provider <> 'nfo' AND NOT EXISTS \
                 (SELECT 1 FROM metadata_overrides o WHERE o.media_item_id = media_item_images.media_item_id \
                  AND o.field_name = media_item_images.kind || '_url' AND o.override_value = media_item_images.url) AND media_item_id",
                // Retain the row id. An uncovered slot is reviewable and has
                // no inherited fields, including fields from legacy item writes.
                "UPDATE media_metadata SET title='', year=NULL, runtime=NULL, overview=NULL, poster_url=NULL, \
                 provider=NULL, provider_id=NULL, release_date=NULL, vote_average=NULL, vote_count=NULL, \
                 content_rating=NULL, needs_review=1, air_date=NULL, still_url=NULL, tagline=NULL, budget=NULL, \
                 revenue=NULL, status=NULL, original_language=NULL, original_country=NULL, absolute_number=NULL, \
                 finale_type=NULL, production_code=NULL, episode_type=NULL, backdrop_url=NULL, \
                 mariner_score=NULL, mariner_popularity=NULL WHERE media_item_id",
            ],
        };
        for chunk in ids.chunks(500) {
            for statement in statements {
                let query = sqlx::QueryBuilder::new(*statement);
                self.execute_for_owners(query, chunk).await?;
            }
            for table in [
                "provider_ids",
                "provider_scores",
                "metadata_translations",
                "alternate_titles",
                "metadata_refresh_state",
            ] {
                let mut query =
                    sqlx::QueryBuilder::new(format!("DELETE FROM {table} WHERE entity_type = "));
                query.push_bind(kind).push(" AND entity_id");
                self.execute_for_owners(query, chunk).await?;
            }
        }
        Ok(())
    }

    async fn execute_for_owners(
        &mut self,
        mut query: sqlx::QueryBuilder<sqlx::Sqlite>,
        ids: &[&str],
    ) -> Result<(), WriteError> {
        checkpoint()?;
        query.push(" IN (");
        let mut values = query.separated(", ");
        for id in ids {
            values.push_bind(*id);
        }
        query.push(")").build().execute(&mut self.conn).await?;
        Ok(())
    }
}
