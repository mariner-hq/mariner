//! WriteActor handlers — enrich.

use super::*;
use crate::models::provider_score::{
    aggregate, scores_from_provider_metadata, validate_score, NewProviderScore, ScoreEntity,
    ScoreMetric, ScoreSample,
};

impl WriteActor {
    /// Persist the score rows one provider's fetched metadata contributes, then
    /// recompute the entity's normalized Mariner aggregates from every row on
    /// record. A provider with no name (NFO import) contributes nothing.
    async fn persist_scores(
        &mut self,
        entity: ScoreEntity,
        entity_id: &str,
        metadata: &ProviderMetadata,
    ) -> Result<(), WriteError> {
        // A named provider contributes score rows; an NFO import (no provider)
        // does not — but the aggregate is still refreshed so a provider-less
        // re-import cannot leave a stale Mariner score behind.
        if !metadata.provider.trim().is_empty() {
            let rows = scores_from_provider_metadata(
                entity,
                entity_id,
                metadata.provider.as_str(),
                metadata.vote_average,
                metadata.vote_count,
                metadata.score,
            );
            if !rows.is_empty() {
                self.upsert_provider_scores(&rows).await?;
            }
        }
        self.refresh_mariner_scores(entity, entity_id).await
    }

    /// Upsert score rows (conflict on entity/provider/metric), exactly as the
    /// registry's uniqueness requires.
    async fn upsert_provider_scores(
        &mut self,
        rows: &[NewProviderScore],
    ) -> Result<(), WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        for row in rows {
            validate_score(row).map_err(WriteError::Repository)?;
            sqlx::query(
                "INSERT INTO provider_scores \
                     (id, entity_type, entity_id, provider, metric, value, scale_min, \
                      scale_max, sample_size, normalized, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
                 ON CONFLICT(entity_type, entity_id, provider, metric) DO UPDATE SET \
                     value = excluded.value, scale_min = excluded.scale_min, \
                     scale_max = excluded.scale_max, sample_size = excluded.sample_size, \
                     normalized = excluded.normalized, updated_at = excluded.updated_at",
            )
            .bind(crate::ProviderScoreRowId::new().to_string())
            .bind(row.entity.as_str())
            .bind(&row.entity_id)
            .bind(row.provider.to_ascii_lowercase())
            .bind(row.metric.as_str())
            .bind(row.value)
            .bind(row.scale_min)
            .bind(row.scale_max)
            .bind(row.sample_size)
            .bind(row.normalized())
            .bind(now)
            .execute(&mut self.conn)
            .await?;
        }
        Ok(())
    }

    /// Recompute `(mariner_score, mariner_popularity)` for an entity from all
    /// its persisted score rows and write them onto the content row.
    async fn refresh_mariner_scores(
        &mut self,
        entity: ScoreEntity,
        entity_id: &str,
    ) -> Result<(), WriteError> {
        let rows: Vec<(f64, String, String, Option<i64>)> = sqlx::query_as(
            "SELECT normalized, metric, provider, sample_size FROM provider_scores \
             WHERE entity_type = ?1 AND entity_id = ?2",
        )
        .bind(entity.as_str())
        .bind(entity_id)
        .fetch_all(&mut self.conn)
        .await?;
        let samples: Vec<ScoreSample> = rows
            .into_iter()
            .filter_map(|(normalized, metric, provider, sample_size)| {
                Some(ScoreSample {
                    provider,
                    metric: ScoreMetric::parse(&metric)?,
                    normalized,
                    sample_size,
                })
            })
            .collect();
        let (score, popularity) = aggregate(&samples);
        match entity {
            ScoreEntity::Movie | ScoreEntity::Episode => {
                // Guarded: a no-op UPDATE would still fire the search-index
                // sync trigger, so only write when the aggregate actually
                // changes (`IS NOT` handles NULLs).
                sqlx::query(
                    "UPDATE media_metadata SET mariner_score = ?1, mariner_popularity = ?2 \
                     WHERE media_item_id = ?3 \
                       AND (mariner_score IS NOT ?1 OR mariner_popularity IS NOT ?2)",
                )
                .bind(score)
                .bind(popularity)
                .bind(entity_id)
                .execute(&mut self.conn)
                .await?;
            }
            ScoreEntity::Show => {
                sqlx::query(
                    "UPDATE tv_shows SET mariner_score = ?1, mariner_popularity = ?2 \
                     WHERE id = ?3 \
                       AND (mariner_score IS NOT ?1 OR mariner_popularity IS NOT ?2)",
                )
                .bind(score)
                .bind(popularity)
                .bind(entity_id)
                .execute(&mut self.conn)
                .await?;
            }
            // Seasons carry no aggregate column (nothing lists by season score).
            ScoreEntity::Season => {}
        }
        Ok(())
    }

    pub(super) async fn execute_enrich_item(
        &mut self,
        item_id: ItemId,
        library_id: LibraryId,
        metadata: &ProviderMetadata,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
        needs_review: bool,
    ) -> Result<(), WriteError> {
        // 1. Upsert media_metadata — the classic item path (music + lone TV
        //    episodes; movies route through `EnrichItemFull` on scan).
        //    No-waste D8: writes the same extended NULLABLE columns as the full
        //    path so music inherits them too.
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let backdrop_url = Self::best_backdrop_url(&metadata.images);
        sqlx::query(
            "INSERT INTO media_metadata \
                 (id, media_item_id, title, year, runtime, overview, poster_url, \
                  backdrop_url, provider_id, provider, release_date, vote_average, vote_count, \
                  content_rating, needs_review, air_date, still_url, tagline, budget, \
                  revenue, status, original_language, original_country, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                         ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25) \
                 ON CONFLICT(media_item_id) DO UPDATE SET \
                 title = excluded.title, \
                 year = excluded.year, \
                 runtime = excluded.runtime, \
                 overview = excluded.overview, \
                 poster_url = excluded.poster_url, \
                 backdrop_url = excluded.backdrop_url, \
                 provider_id = excluded.provider_id, \
                 provider = excluded.provider, \
                 release_date = excluded.release_date, \
                 vote_average = excluded.vote_average, \
                 vote_count = excluded.vote_count, \
                 content_rating = excluded.content_rating, \
                 needs_review = excluded.needs_review, \
                 air_date = excluded.air_date, still_url = excluded.still_url, \
                 tagline = excluded.tagline, budget = excluded.budget, revenue = excluded.revenue, \
                 status = excluded.status, original_language = excluded.original_language, \
                 original_country = excluded.original_country, updated_at = excluded.updated_at",
        )
        .bind(MediaMetadataId::new())
        .bind(item_id.clone())
        .bind(&metadata.title)
        .bind(metadata.year)
        .bind(metadata.runtime)
        .bind(&metadata.overview)
        .bind(&metadata.poster_url)
        .bind(backdrop_url.as_deref())
        // NFO-derived metadata carries an empty provider id/name — store NULL.
        .bind(non_empty(metadata.provider_id.as_str()))
        .bind(non_empty(metadata.provider.as_str()))
        .bind(&metadata.release_date)
        .bind(metadata.vote_average)
        .bind(metadata.vote_count)
        .bind(metadata.content_rating.as_deref())
        .bind(needs_review)
        .bind(mariner_types::iso_date_to_epoch(
            metadata.release_date.as_deref(),
        )) // air_date ≈ release date.
        // A movie's still_url is meaningless (backdrops live in backdrop_url)
        // and lone episodes have no still on this path — keep it NULL
        //
        .bind(None::<&str>)
        .bind(metadata.tagline.as_deref())
        .bind(metadata.budget)
        .bind(metadata.revenue)
        .bind(metadata.status.as_deref())
        .bind(metadata.original_language.as_deref())
        .bind(metadata.original_country.as_deref())
        .bind(now)
        .bind(now)
        .execute(&mut self.conn)
        .await?;

        // Artwork variants — the same single-statement upsert the
        // full path uses; music poster + lone-episode art land here.
        self.insert_images(
            TableName::MediaItemImages,
            "media_item_id",
            item_id.as_str(),
            &metadata.provider,
            &metadata.images,
        )
        .await?;

        match library_type {
            LibraryType::Tv => {
                self.write_tv_linkage(item_id.clone(), library_id, parsed)
                    .await?;
            }
            LibraryType::Music => {
                self.write_music_linkage(item_id.clone(), metadata, parsed)
                    .await?;
            }
            _ => {}
        }

        // No-waste D8: trailers + provider ids are persisted on the classic
        // path too (music has no registry entity — its ids are skipped; lone
        // TV episodes seed 'episode' rows).
        self.insert_trailers(
            TableName::MediaItemTrailers,
            "media_item_id",
            item_id.as_str(),
            &metadata.provider,
            &metadata.trailers,
        )
        .await?;
        let entity_type = match library_type {
            LibraryType::Movie => Some("movie"),
            LibraryType::Tv => Some("episode"),
            _ => None,
        };
        if let Some(entity_type) = entity_type {
            self.insert_entity_provider_ids(
                entity_type,
                item_id.as_str(),
                &metadata.provider,
                non_empty(metadata.provider_id.as_str()),
                &metadata.remote_ids,
            )
            .await?;
        }

        self.write_companies(item_id.clone(), &metadata.provider, &metadata.companies)
            .await?;
        self.write_genres(item_id.clone(), &metadata.provider, &metadata.genres)
            .await?;
        self.write_cast(item_id.clone(), &metadata.provider, &metadata.cast)
            .await?;
        let score_entity_id = item_id.as_str().to_owned();
        self.write_crew(item_id, &metadata.provider, &metadata.crew)
            .await?;

        if let Some(entity) = entity_type.and_then(ScoreEntity::parse) {
            self.persist_scores(entity, &score_entity_id, metadata)
                .await?;
        }

        Ok(())
    }
    pub(super) async fn execute_enrich_show(
        &mut self,
        show_id: ShowId,
        metadata: &ProviderMetadata,
    ) -> Result<(), WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        sqlx::query(
            "UPDATE tv_shows SET provider_id = ?2, provider = ?3, \
                 poster_url = ?4, overview = ?5, year = ?6, content_rating = ?7, \
                 updated_at = ?8 WHERE id = ?1",
        )
        .bind(&show_id)
        // NFO-derived metadata carries an empty provider id/name — store NULL
        // (same guard the item paths use; an empty string must never be stored
        // as if it were a real id).
        .bind(non_empty(metadata.provider_id.as_str()))
        .bind(non_empty(metadata.provider.as_str()))
        .bind(metadata.poster_url.as_deref())
        .bind(metadata.overview.as_deref())
        .bind(metadata.year)
        .bind(metadata.content_rating.as_deref())
        .bind(now)
        .execute(&mut self.conn)
        .await?;

        // One batched season lookup — the per-season find in the loop below
        // would be N round trips per show (shows are small, but the actor
        // is the single writer; every query there is serialized).
        let by_number: std::collections::HashMap<i64, TvSeason> =
            tv_season::find_by_show_id(&mut self.conn, show_id.clone())
                .await?
                .into_iter()
                .map(|s| (s.season_number, s))
                .collect();

        for s in &metadata.seasons {
            if let Some(season) = by_number.get(&s.season_number) {
                let now = crate::util::now_secs().map_err(|e| {
                    WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                })?;
                sqlx::query(
                    "UPDATE tv_seasons SET poster_url = ?2, overview = ?3, name = ?4, \
                         updated_at = ?5 WHERE id = ?1",
                )
                .bind(&season.id)
                .bind(s.poster_url.as_deref())
                .bind(s.overview.as_deref())
                .bind(s.name.as_deref())
                .bind(now)
                .execute(&mut self.conn)
                .await?;
            }
        }

        self.persist_scores(ScoreEntity::Show, show_id.as_str(), metadata)
            .await?;

        Ok(())
    }
    /// Enrich a TV show AND its full season → episode subtree (phase-3 path).
    ///
    /// In ONE write-actor transaction (the caller batches commands in a txn):
    ///   * updates `tv_shows` with the extended fields,
    ///   * upserts each season's provider ids + returns a season count,
    ///   * matches each embedded episode to a local present file by
    ///     `(season_number, episode_number)` and upserts `media_metadata`
    ///     (NFO/override-preserving: only when absent/fallback/needs_review),
    ///   * records provider ids for the show + each written episode,
    ///   * persists trailers into `media_item_trailers`.
    ///
    /// The write-SQL lives here inside `write_actor.rs` (the grep guard allows
    /// writes only in this file / `activity_feed`).
    pub(super) async fn execute_enrich_show_full(
        &mut self,
        show_id: ShowId,
        library_id: LibraryId,
        metadata: &ProviderMetadata,
    ) -> Result<EnrichShowFullResult, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let mut result = EnrichShowFullResult::default();

        // 1. Show row (extended columns + provider id + provider).
        let backdrop_url = Self::best_backdrop_url(&metadata.images);
        self.execute_generic_update(
            TableName::TvShows,
            &[
                "provider_id",
                "provider",
                "poster_url",
                "backdrop_url",
                "overview",
                "year",
                "content_rating",
                "updated_at",
                "status",
                "original_language",
                "original_country",
                "first_aired",
                "last_aired",
                "next_aired",
                "average_runtime",
                "slug",
                "score",
                "original_network",
            ],
            &[
                // NFO-origin metadata carries an empty provider id/name — the
                // `non_empty` guard stores NULL instead of an empty-string id
                // (mirrors the item paths; an empty key must never seed the
                // registry).
                SqlValue::opt_text(non_empty(metadata.provider_id.as_str())),
                SqlValue::opt_text(non_empty(metadata.provider.as_str())),
                SqlValue::opt_text(metadata.poster_url.as_deref()),
                SqlValue::opt_text(backdrop_url.as_deref()),
                SqlValue::opt_text(metadata.overview.as_deref()),
                SqlValue::opt_integer(metadata.year),
                SqlValue::opt_text(metadata.content_rating.as_deref()),
                SqlValue::integer(now),
                SqlValue::opt_text(metadata.status.as_deref()),
                SqlValue::opt_text(metadata.original_language.as_deref()),
                SqlValue::opt_text(metadata.original_country.as_deref()),
                SqlValue::opt_integer(mariner_types::iso_date_to_epoch(
                    metadata.first_aired.as_deref(),
                )),
                SqlValue::opt_integer(mariner_types::iso_date_to_epoch(
                    metadata.last_aired.as_deref(),
                )),
                SqlValue::opt_integer(mariner_types::iso_date_to_epoch(
                    metadata.next_aired.as_deref(),
                )),
                SqlValue::opt_integer(metadata.average_runtime),
                SqlValue::opt_text(metadata.slug.as_deref()),
                SqlValue::opt_real(metadata.score),
                SqlValue::opt_text(metadata.networks.first().map(|n| n.name.as_str())),
            ],
            &["id"],
            &[SqlValue::text(show_id.as_str())],
        )
        .await?;
        result.shows_updated = 1;

        // Show-level normalized scores (the entity the browse engine lists by).
        self.persist_scores(ScoreEntity::Show, show_id.as_str(), metadata)
            .await?;

        // 2. Seasons: update name/poster/overview/year/air_date + record ids.
        let by_number: std::collections::HashMap<i64, TvSeason> =
            tv_season::find_by_show_id(&mut self.conn, show_id.clone())
                .await?
                .into_iter()
                .map(|s| (s.season_number, s))
                .collect();
        for s in &metadata.seasons {
            if let Some(season) = by_number.get(&s.season_number) {
                // Season names must never land NULL: TVDb ships null season
                // names for many shows, and a NULL name flagged the show as
                // unresolved forever. Fall back to "Season N" — mirrors the
                // episode-title "unnamed" marker.
                let season_name = s
                    .name
                    .as_deref()
                    .filter(|n| !n.trim().is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Season {}", s.season_number));
                self.execute_generic_update(
                    TableName::TvSeasons,
                    &[
                        "poster_url",
                        "overview",
                        "name",
                        "year",
                        "air_date",
                        "updated_at",
                    ],
                    &[
                        SqlValue::opt_text(s.poster_url.as_deref()),
                        SqlValue::opt_text(s.overview.as_deref()),
                        SqlValue::opt_text(Some(season_name.as_str())),
                        SqlValue::opt_integer(s.year),
                        SqlValue::opt_integer(mariner_types::iso_date_to_epoch(
                            s.air_date.as_deref(),
                        )),
                        SqlValue::integer(now),
                    ],
                    &["id"],
                    &[SqlValue::text(season.id.as_str())],
                )
                .await?;
                result.seasons_updated += 1;

                // Record the season's provider ids (seasons are first-class:
                // same registry capture as shows and episodes).
                self.insert_entity_provider_ids(
                    "season",
                    season.id.as_str(),
                    &metadata.provider,
                    s.provider_id.as_deref(),
                    &s.remote_ids,
                )
                .await?;

                // Persist the season's own trailers (seasons are first-class).
                self.insert_trailers(
                    TableName::TvSeasonTrailers,
                    "season_id",
                    season.id.as_str(),
                    &metadata.provider,
                    &s.trailers,
                )
                .await?;
            }
        }

        // 3. Show provider ids (remote + primary). Direct inserts inside the
        //    actor (can't re-enter via the repo's write-actor handle).
        self.insert_entity_provider_ids(
            "show",
            show_id.as_str(),
            &metadata.provider,
            // `non_empty` guard: an empty provider id must not seed an
            // empty-key registry row (mirrors the item paths).
            non_empty(metadata.provider_id.as_str()),
            &metadata.remote_ids,
        )
        .await?;

        // 4. Episodes: match (season_number, episode_number) → media_items row
        //    in THIS show (falling back to the provider's season-agnostic
        //    `absolute_number` when the exact pair misses — see below), then
        //    upsert media_metadata ONLY when absent/fallback/needs_review
        //    (NFO + overrides preserved).
        //
        //    One batched lookup per show, scoped by `ts.show_id`: two shows in
        //    one library can both have an S1E1, and an unscoped match would
        //    write one show's episode metadata + provider-id rows onto the
        //    other's files. The batch is served by tv_seasons(show_id) + the
        //    (season_id, episode_number) index, so it is O(episodes) — not
        //    O(library items) per episode.
        let local_episodes: std::collections::HashMap<(i64, i64), ItemId> = sqlx::query_as(
            "SELECT ts.season_number, mi.episode_number, mi.id \
             FROM media_items mi JOIN tv_seasons ts ON ts.id = mi.season_id \
             WHERE ts.show_id = ?1 AND mi.library_id = ?2 AND mi.missing_since IS NULL",
        )
        .bind(show_id.clone())
        .bind(library_id.clone())
        .fetch_all(&mut self.conn)
        .await?
        .into_iter()
        .map(|(s, e, id): (i64, i64, String)| {
            let item_id = ItemId::parse_str(&id)?;
            Ok::<_, WriteError>(((s, e), item_id))
        })
        .collect::<Result<_, WriteError>>()?;

        // Exact (season_number, episode_number) → local media_items row. A
        // provider may number episodes differently from the local files
        // (season offsets, specials folded into a numbered season,...), so
        // an exact miss is not always a missing file: TVDb's season-agnostic
        // `absolute_number` maps onto the 1-based position of the sorted
        // local episode sequence.
        let resolve_local =
            |season: i64, episode: i64| local_episodes.get(&(season, episode)).cloned();

        // Absolute-number fallback, completeness-guarded: the 1-based
        // position is only trustworthy when every season's local episode
        // numbers are exactly 1..=max. A gap (e.g. {1,2,4}) would shift every
        // later position onto the wrong file, so the fallback is disabled
        // entirely for such shows (they keep the D3 WARN + skip below).
        // Season 0 (Specials) is excluded from the sequence entirely —
        // providers' absolute numbering counts regular episodes only, so
        // including specials would shift every later position by the
        // specials count and map provider episodes onto the wrong files.
        let mut local_keys: Vec<(i64, i64)> = local_episodes
            .keys()
            .copied()
            .filter(|(s, _)| *s >= 1)
            .collect();
        local_keys.sort_unstable();
        let absolute_index_complete = {
            let mut by_season: std::collections::HashMap<i64, Vec<i64>> =
                std::collections::HashMap::new();
            for (s, e) in &local_keys {
                by_season.entry(*s).or_default().push(*e);
            }
            by_season.into_values().all(|mut eps| {
                eps.sort_unstable();
                eps.iter().enumerate().all(|(i, e)| *e == i as i64 + 1)
            })
        };
        let resolve_absolute = |ep: &ProviderEpisode| -> Option<ItemId> {
            // 0/None means the provider shipped no absolute number; season 0
            // (specials) episodes are never resolved through the absolute
            // sequence (it excludes them).
            let n = ep.absolute_number?;
            if n < 1 || ep.season_number < 1 {
                return None;
            }
            if !absolute_index_complete {
                return None;
            }
            let (season, episode) = (ep.season_number, ep.episode_number);
            let (local_season, local_episode) = *local_keys.get(n as usize - 1)?;
            // Only a real renumbering counts: the same-numbered pair is the
            // exact-match path (already missed above), so a same pair here
            // would be an index artifact.
            if (local_season, local_episode) == (season, episode) {
                return None;
            }
            tracing::debug!(
                season,
                episode,
                local_season,
                local_episode,
                "enrich_show_full: absolute match: provider S{season}e{episode} -> local S{local_season}e{local_episode}"
            );
            local_episodes.get(&(local_season, local_episode)).cloned()
        };

        for s in &metadata.seasons {
            for ep in &s.episodes {
                let Some(item_id) = resolve_local(ep.season_number, ep.episode_number)
                    .or_else(|| resolve_absolute(ep))
                else {
                    // D3: no local file for this provider episode — skip with a
                    // WARN so a provider/library mismatch is visible instead of
                    // a silent gap in the episode grid.
                    tracing::warn!(
                        season = ep.season_number,
                        episode = ep.episode_number,
                        "enrich_show_full: no local episode file for provider episode — skipped (D3)"
                    );
                    continue;
                };
                if Self::upsert_episode_metadata_guarded(
                    &mut self.conn,
                    item_id.as_str(),
                    &metadata.provider,
                    ep,
                )
                .await?
                {
                    result.episodes_written += 1;
                }

                // Record episode provider ids (provider_id + any remote ids).
                self.insert_entity_provider_ids(
                    "episode",
                    item_id.as_str(),
                    &metadata.provider,
                    ep.provider_id.as_deref(),
                    &ep.remote_ids,
                )
                .await?;

                // Show-level genres + companies attach to every episode
                // (convention: join tables live at the media_item_id
                // level, so a show's tags are duplicated across its episodes —
                // that is how genre/person browse derives show membership).
                // The show's own `characters[]`/`credits` cast+crew are a
                // recorded deferral: no show-level cast/crew join
                // tables exist yet, so the mappers' harvest is not persisted
                // (re-derivable from the episode tags; not silently dropped).
                self.write_genres(item_id.clone(), &metadata.provider, &metadata.genres)
                    .await?;
                self.write_companies(item_id.clone(), &metadata.provider, &metadata.companies)
                    .await?;

                // The episode's still is an artwork variant too —
                // one row per still, idempotent on (item, kind, url), so the
                // image cache can serve episode stills (Next-Up backdrops).
                if let Some(still) = ep.still_url.as_deref().filter(|s| !s.is_empty()) {
                    let still_image = ProviderImage::new(still, "still");
                    self.insert_images(
                        TableName::MediaItemImages,
                        "media_item_id",
                        item_id.as_str(),
                        &metadata.provider,
                        std::slice::from_ref(&still_image),
                    )
                    .await?;
                }
            }
        }

        // Reverse-direction completeness: local episode files the
        // provider's episode list doesn't cover keep their metadata NULL
        // silently — count and warn once per show (mirrors the per-episode D3
        // warn for provider episodes without a local file).
        let covered: std::collections::HashSet<(i64, i64)> = metadata
            .seasons
            .iter()
            .flat_map(|s| {
                s.episodes
                    .iter()
                    .map(move |ep| (s.season_number, ep.episode_number))
            })
            .collect();
        let unmatched: usize = local_episodes
            .keys()
            .filter(|(s, e)| !covered.contains(&(*s, *e)))
            .count();
        if unmatched > 0 {
            tracing::warn!(
                show_id = %show_id,
                unmatched,
                "enrich_show_full: {unmatched} local episode files have no provider episode — left unenriched"
            );
        }

        // 5. Show-level trailers → `tv_show_trailers` (multi-value, keyed by
        //    show). `media_item_trailers` is per-media-item (movies + episode
        //    files); a show-level trailer has no natural item key, so it gets
        //    its own table keyed by `tv_shows.id`.
        self.insert_trailers(
            TableName::TvShowTrailers,
            "show_id",
            show_id.as_str(),
            &metadata.provider,
            &metadata.trailers,
        )
        .await?;

        // 6. Show-level artwork variants — poster + backdrop rows
        //    keyed by `tv_shows.id`, same single-statement upsert shape.
        self.insert_images(
            TableName::TvShowImages,
            "show_id",
            show_id.as_str(),
            &metadata.provider,
            &metadata.images,
        )
        .await?;

        Ok(result)
    }
    /// Upsert a single episode's `media_metadata` row, but ONLY when the
    /// existing row is absent / `provider='fallback'` / `needs_review=1` — never
    /// clobber a verified/NFO row or a user override. Returns `true` when a row
    /// was written, `false` when the existing row was preserved.
    ///
    /// One statement: fresh insert when no row exists; on conflict the `WHERE`
    /// guard preserves verified/NFO rows (update skipped, `rows_affected ==
    /// 0`). The existing row's id is never replaced (overrides keep pointing at
    /// it), and `needs_review` is cleared on write — definitive show-tree data
    /// never needs review.
    pub(super) async fn upsert_episode_metadata_guarded(
        conn: &mut SqliteConnection,
        item_id: &str,
        provider: &str,
        ep: &ProviderEpisode,
    ) -> Result<bool, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // Providers routinely ship unnamed episodes for non-English series
        // (TVDb `name` is null for many Arabic/Asian shows). The empty title
        // is the canonical "unnamed" marker: the DTO maps it to a null
        // `title` and the UI renders the localized "Episode N" label from
        // `episode_number` — never bake an English display string into the DB
        // (stored titles are content, not chrome; a hardcoded "Episode N"
        // would not follow the UI's locale).

        let r = sqlx::query(
            "INSERT INTO media_metadata \
                 (id, media_item_id, title, year, runtime, overview, poster_url, provider, \
                  air_date, still_url, vote_average, vote_count, absolute_number, \
                  finale_type, production_code, episode_type, needs_review, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19) \
             ON CONFLICT(media_item_id) DO UPDATE SET \
                 title=excluded.title, year=excluded.year, runtime=excluded.runtime, \
                 overview=excluded.overview, poster_url=excluded.poster_url, \
                 provider=excluded.provider, needs_review=excluded.needs_review, \
                 air_date=excluded.air_date, \
                 still_url=excluded.still_url, vote_average=excluded.vote_average, \
                 vote_count=excluded.vote_count, absolute_number=excluded.absolute_number, \
                 finale_type=excluded.finale_type, production_code=excluded.production_code, \
                 episode_type=excluded.episode_type, updated_at=excluded.updated_at \
                 WHERE needs_review = 1 OR provider = 'fallback'",
        )
        .bind(MediaMetadataId::new())
        .bind(item_id)
        .bind(ep.name.as_deref().unwrap_or(""))
        .bind(ep.year)
        .bind(ep.runtime)
        .bind(ep.overview.as_deref())
        .bind(ep.still_url.as_deref())
        .bind(provider)
        .bind(mariner_types::iso_date_to_epoch(ep.air_date.as_deref()))
        .bind(ep.still_url.as_deref())
        .bind(ep.vote_average)
        .bind(ep.vote_count)
        .bind(ep.absolute_number)
        .bind(ep.finale_type.as_deref())
        .bind(ep.production_code.as_deref())
        // `episode_type` is the provider's raw label (TMDb `episode_type`,
        // falling back to TVDb `finale_type`) — NULL when neither supplies one
        // (never fabricate a value the provider didn't return).
        .bind(ep.episode_type.as_deref().or(ep.finale_type.as_deref()))
        .bind(false)
        .bind(now)
        .bind(now)
        .execute(conn)
        .await?;
        Ok(r.rows_affected() > 0)
    }
    /// Enrich a single movie/music/episode item with the FULL provider metadata
    /// set: upsert `media_metadata` with the
    /// extended fields, record provider ids, and persist trailers.
    ///
    /// Runs inside the actor's single-connection transaction like every other
    /// handler — all writes stay in `write_actor.rs` (verify.sh grep guard).
    pub(super) async fn execute_enrich_item_full(
        &mut self,
        item_id: ItemId,
        metadata: &ProviderMetadata,
        library_type: &LibraryType,
        needs_review: bool,
    ) -> Result<EnrichItemFullResult, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let mut result = EnrichItemFullResult::default();

        // Registry entity type from the library type (resolved by the service):
        // the provider_ids CHECK allows 'movie' | 'episode' (a lone TV episode);
        // music has no registry entity, so its provider ids are skipped.
        let entity_type: Option<&'static str> = match library_type {
            LibraryType::Movie => Some("movie"),
            LibraryType::Tv => Some("episode"),
            _ => None,
        };

        // 1. Upsert `media_metadata` for the item, merging provider values over
        //    the existing row's nullable extended fields. `ON CONFLICT` on the
        //    standard columns preserves identity; `metadata_overrides` (user
        //    edits) are a separate table and are never touched here. The
        //    `DO UPDATE... WHERE` guard (M7) mirrors `upsert_episode_metadata_guarded`:
        //    a row is only refreshed when it is absent (plain INSERT), flagged
        //    `needs_review`, or a `fallback` title — never clobber a verified row.
        let backdrop_url = Self::best_backdrop_url(&metadata.images);
        sqlx::query(
            "INSERT INTO media_metadata \
                 (id, media_item_id, title, year, runtime, overview, poster_url, \
                  backdrop_url, provider_id, provider, release_date, vote_average, vote_count, \
                  content_rating, needs_review, air_date, still_url, tagline, budget, \
                  revenue, status, original_language, original_country, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                     ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25) \
             ON CONFLICT(media_item_id) DO UPDATE SET \
                 title = excluded.title, year = excluded.year, runtime = excluded.runtime, \
                 overview = excluded.overview, poster_url = excluded.poster_url, \
                 backdrop_url = excluded.backdrop_url, \
                 provider_id = excluded.provider_id, provider = excluded.provider, \
                 release_date = excluded.release_date, vote_average = excluded.vote_average, \
                 vote_count = excluded.vote_count, content_rating = excluded.content_rating, \
                 needs_review = excluded.needs_review, \
                 air_date = excluded.air_date, still_url = excluded.still_url, \
                 tagline = excluded.tagline, budget = excluded.budget, revenue = excluded.revenue, \
                 status = excluded.status, original_language = excluded.original_language, \
                 original_country = excluded.original_country, updated_at = excluded.updated_at \
                 WHERE needs_review = 1 OR provider = 'fallback'",
        )
        .bind(MediaMetadataId::new())
        .bind(item_id.clone())
        .bind(&metadata.title)
        .bind(metadata.year)
        .bind(metadata.runtime)
        .bind(metadata.overview.as_deref())
        .bind(metadata.poster_url.as_deref())
        .bind(backdrop_url.as_deref())
        // NFO-derived metadata carries an empty provider id/name — store NULL
        // rather than a misleading "".
        .bind(non_empty(metadata.provider_id.as_str()))
        .bind(non_empty(metadata.provider.as_str()))
        .bind(metadata.release_date.as_deref())
        .bind(metadata.vote_average)
        .bind(metadata.vote_count)
        .bind(metadata.content_rating.as_deref())
        .bind(needs_review)
        .bind(mariner_types::iso_date_to_epoch(
            metadata.release_date.as_deref(),
        )) // air_date ≈ release date.
        // A movie's still_url is meaningless (backdrops live in backdrop_url)
        // and lone episodes have no still on this path — keep it NULL
        //
        .bind(None::<&str>)
        .bind(metadata.tagline.as_deref())
        .bind(metadata.budget)
        .bind(metadata.revenue)
        .bind(metadata.status.as_deref())
        .bind(metadata.original_language.as_deref())
        .bind(metadata.original_country.as_deref())
        .bind(now)
        .bind(now)
        .execute(&mut self.conn)
        .await?;
        result.items_written = 1;

        // 1b. Artwork variants — poster + backdrop rows, idempotent
        //     on (media_item_id, kind, url). Cache state is untouched here.
        self.insert_images(
            TableName::MediaItemImages,
            "media_item_id",
            item_id.as_str(),
            &metadata.provider,
            &metadata.images,
        )
        .await?;

        // 2. Record provider ids (primary + any cross-provider remote ids).
        //    Music items have no registry entity (provider_ids CHECK), so they
        //    skip this step entirely. NFO metadata has no provider id — nothing
        //    to seed.
        if let Some(entity_type) = entity_type {
            self.insert_entity_provider_ids(
                entity_type,
                item_id.as_str(),
                &metadata.provider,
                non_empty(metadata.provider_id.as_str()),
                &metadata.remote_ids,
            )
            .await?;
        }

        // 3. Trailers are first-class for movies/shows — persist them.
        self.insert_trailers(
            TableName::MediaItemTrailers,
            "media_item_id",
            item_id.as_str(),
            &metadata.provider,
            &metadata.trailers,
        )
        .await?;

        // 4. Genre / cast / crew joins — same enrichment writes as the classic
        //    item path so `EnrichItemFull` is a drop-in superset (no data left
        //    behind when movie libraries route through it).
        self.write_companies(item_id.clone(), &metadata.provider, &metadata.companies)
            .await?;
        self.write_genres(item_id.clone(), &metadata.provider, &metadata.genres)
            .await?;
        self.write_cast(item_id.clone(), &metadata.provider, &metadata.cast)
            .await?;
        let score_entity_id = item_id.as_str().to_owned();
        self.write_crew(item_id, &metadata.provider, &metadata.crew)
            .await?;

        if let Some(entity) = entity_type.and_then(ScoreEntity::parse) {
            self.persist_scores(entity, &score_entity_id, metadata)
                .await?;
        }

        Ok(result)
    }
    /// Insert an entity's own provider id + remote ids into `provider_ids`.
    /// `entity_type` must be one of the registry CHECK values ('movie' | 'show'
    /// | 'season' | 'episode' | 'person' | 'genre' | 'company'). Direct actor
    /// writes — can't re-enter via the repo's write-actor handle.
    pub(super) async fn insert_entity_provider_ids(
        &mut self,
        entity_type: &str,
        entity_id: &str,
        provider: &str,
        provider_key: Option<&str>,
        remote_ids: &[ProviderRemoteId],
    ) -> Result<(), WriteError> {
        // Collect every (provider, key) pair — the entity's own canonical key
        // plus each remote id — and write them in ONE multi-row upsert. This
        // runs per show/season/episode/person on the single serial writer, so
        // the per-row form would cost one statement + one clock read per id.
        let mut rows: Vec<(&str, &str)> = Vec::with_capacity(remote_ids.len() + 1);
        if let Some(key) = provider_key {
            rows.push((provider, key));
        }
        for r in remote_ids {
            rows.push((r.source.as_str(), r.id.as_str()));
        }
        if rows.is_empty() {
            return Ok(());
        }
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT INTO provider_ids \
             (id, entity_type, entity_id, provider, provider_key, created_at, updated_at) ",
        );
        qb.push_values(rows.iter(), |mut b, (provider, key)| {
            b.push_bind(ProviderIdRowId::new().to_string())
                .push_bind(entity_type)
                .push_bind(entity_id)
                // Provider SOURCE names are normalized to lowercase at the
                // registry boundary (TVDb "IMDB" vs TMDb "imdb" — D2); keys
                // are NOT normalized (EIDR ids are case-significant).
                .push_bind(provider.to_ascii_lowercase())
                .push_bind(key)
                .push_bind(now)
                .push_bind(now);
        });
        qb.push(
            " ON CONFLICT(entity_type, provider, provider_key) \
             DO UPDATE SET updated_at = excluded.updated_at",
        );
        qb.build().execute(&mut self.conn).await?;
        Ok(())
    }
    /// Upsert provider-returned trailers into one of the three trailer tables
    /// (`media_item_trailers` / `tv_show_trailers` / `tv_season_trailers`) —
    /// they share one column shape; only the owner key column differs. All
    /// entries go in ONE multi-row upsert (conflict on
    /// `(owner, provider, provider_key)`), so a show's whole trailer set is a
    /// single statement on the serial writer rather than one per trailer (M3).
    /// `runtime` has no storage column (dropped).
    pub(super) async fn insert_trailers(
        &mut self,
        table: TableName,
        owner_column: &str,
        owner_id: &str,
        provider: &str,
        trailers: &[ProviderTrailer],
    ) -> Result<(), WriteError> {
        // Skip entries without any key (a trailer must have a provider id or a
        // resolvable URL to be addressable).
        let entries: Vec<&ProviderTrailer> = trailers
            .iter()
            .filter(|t| t.provider_id.is_some() || t.url.as_deref().is_some_and(|u| !u.is_empty()))
            .collect();
        if entries.is_empty() {
            return Ok(());
        }
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!(
            "INSERT INTO {} \
             (id, {owner_column}, provider, provider_key, name, url, site, kind, \
              is_official, language, published_at, created_at, updated_at) ",
            table.as_str(),
        ));
        qb.push_values(entries.iter(), |mut b, t| {
            let key = t
                .provider_id
                .as_deref()
                .unwrap_or(t.url.as_deref().unwrap_or(""));
            b.push_bind(TrailerId::new().to_string())
                .push_bind(owner_id)
                .push_bind(provider)
                .push_bind(key)
                .push_bind(t.name.as_deref())
                .push_bind(t.url.as_deref())
                .push_bind(t.site.as_deref())
                .push_bind(t.kind.as_deref())
                .push_bind(t.is_official.map(i64::from))
                .push_bind(t.language.as_deref())
                .push_bind(t.published_at)
                .push_bind(now)
                .push_bind(now);
        });
        qb.push(format!(
            " ON CONFLICT({owner_column}, provider, provider_key) \
             DO UPDATE SET name = excluded.name, url = excluded.url, \
                 site = excluded.site, kind = excluded.kind, \
                 is_official = excluded.is_official, language = excluded.language, \
                 published_at = excluded.published_at, updated_at = excluded.updated_at"
        ));
        qb.build().execute(&mut self.conn).await?;
        Ok(())
    }
    /// Upsert provider-returned image variants into one of the image tables
    /// (`media_item_images` / `tv_show_images` / `tv_season_images` /
    /// `people_images`) — they share one column shape; only the owner key
    /// column differs. All entries go in ONE multi-row upsert
    /// (conflict on `(owner, kind, url)`), so a whole artwork set is a single
    /// statement on the serial writer. Cache state (`content_type` /
    /// `cached_at` / `cached_size`) is deliberately NOT touched here — it
    /// belongs to the image-cache lifecycle, not enrichment.
    pub(super) async fn insert_images(
        &mut self,
        table: TableName,
        owner_column: &str,
        owner_id: &str,
        provider: &str,
        images: &[ProviderImage],
    ) -> Result<(), WriteError> {
        let rows: Vec<(String, &ProviderImage)> = images
            .iter()
            .map(|img| (owner_id.to_owned(), img))
            .collect();
        self.insert_images_per_owner(table, owner_column, provider, &rows)
            .await
    }
    /// The multi-owner form of [`Self::insert_images`]: each row carries its
    /// own owner id. People headshots need this — one `people_images` row per
    /// distinct person, all in one statement.
    pub(super) async fn insert_images_per_owner(
        &mut self,
        table: TableName,
        owner_column: &str,
        provider: &str,
        rows: &[(String, &ProviderImage)],
    ) -> Result<(), WriteError> {
        if rows.is_empty() {
            return Ok(());
        }
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!(
            "INSERT INTO {} \
             (id, {owner_column}, kind, provider, url, width, height, language, score, sort, \
              created_at, updated_at) ",
            table.as_str(),
        ));
        qb.push_values(rows.iter().enumerate(), |mut b, (i, (owner_id, img))| {
            let kind = img.image_type.as_deref().unwrap_or("poster");
            b.push_bind(ImageId::new().to_string())
                .push_bind(owner_id.as_str())
                .push_bind(kind)
                .push_bind(provider)
                .push_bind(&img.url)
                .push_bind(img.width)
                .push_bind(img.height)
                .push_bind(img.language.as_deref())
                .push_bind(img.score)
                .push_bind(i as i64)
                .push_bind(now)
                .push_bind(now);
        });
        // `sort = excluded.sort` re-enumerates the provider order on every
        // harvest — fine today (sort carries no user meaning yet); revisit if
        // it ever becomes a user preference.
        qb.push(format!(
            " ON CONFLICT({owner_column}, kind, url) \
             DO UPDATE SET provider = excluded.provider, \
                 width = excluded.width, height = excluded.height, \
                 language = excluded.language, score = excluded.score, \
                 sort = excluded.sort, updated_at = excluded.updated_at"
        ));
        qb.build().execute(&mut self.conn).await?;
        Ok(())
    }
    /// The best backdrop variant from a provider's image list — highest
    /// scored, then highest-resolution "backdrop". The poster URL is
    /// written to `poster_url` separately and stays the universal fallback.
    pub(super) fn best_backdrop_url(images: &[ProviderImage]) -> Option<String> {
        images
            .iter()
            .filter(|i| i.image_type.as_deref() == Some("backdrop"))
            .max_by(|a, b| cmp_optional_f64(a.score, b.score).then(a.width.cmp(&b.width)))
            .map(|i| i.url.clone())
    }
}
