use super::*;
use crate::models::provider_score::ScoreEntity;

#[derive(sqlx::FromRow)]
struct LocalEpisode {
    season_number: i64,
    episode_number: i64,
    id: ItemId,
    path: String,
    season_id: SeasonId,
    unbound_user_title: bool,
}

impl WriteActor {
    pub(super) async fn execute_enrich_item(
        &mut self,
        item_id: ItemId,
        library_id: LibraryId,
        metadata: &ProviderMetadata,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
        needs_review: bool,
    ) -> Result<(), WriteError> {
        // Classic path for music and lone TV episodes (movies go through
        // `EnrichItemFull`); writes the same extended nullable columns so music
        // inherits them too.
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
        .bind(non_empty(metadata.provider_id.as_str()))
        .bind(non_empty(metadata.provider.as_str()))
        .bind(&metadata.release_date)
        .bind(metadata.vote_average)
        .bind(metadata.vote_count)
        .bind(metadata.content_rating.as_deref())
        .bind(needs_review || metadata.needs_review)
        .bind(mariner_types::iso_date_to_epoch(
            metadata.release_date.as_deref(),
        )) // air_date ≈ release date.
        // A movie's still is meaningless (backdrops live in backdrop_url) and
        // this path has no episode still — keep it NULL.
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

        // Same artwork upsert as the full path — music posters and lone-episode
        // art land here.
        self.insert_images(
            TableName::MediaItemImages,
            "media_item_id",
            item_id.as_str(),
            &metadata.provider,
            &metadata.images,
        )
        .await?;

        if let Some(entity_type) = match library_type {
            LibraryType::Movie => Some("movie"),
            LibraryType::Tv => Some("episode"),
            _ => None,
        } {
            self.replace_translations(
                entity_type,
                item_id.as_str(),
                &metadata.provider,
                &metadata.translations,
            )
            .await?;
            if entity_type == "movie" {
                self.replace_alternate_titles(
                    "movie",
                    item_id.as_str(),
                    &metadata.provider,
                    metadata,
                )
                .await?;
            }
        }

        match library_type {
            LibraryType::Tv => {
                self.write_tv_linkage(item_id.clone(), library_id, parsed)
                    .await?;
            }
            LibraryType::Music => {
                self.write_music_linkage(item_id.clone(), metadata, parsed, parsed.track_number)
                    .await?;
            }
            _ => {}
        }

        // Trailers + provider ids are persisted here too (music has no registry
        // entity — its ids are skipped; lone episodes seed 'episode' rows).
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
            "UPDATE tv_shows SET title = ?2, provider_id = ?3, provider = ?4, \
                 poster_url = ?5, overview = ?6, year = ?7, content_rating = ?8, \
                 updated_at = ?9 WHERE id = ?1",
        )
        .bind(&show_id)
        .bind(metadata.title.trim())
        .bind(non_empty(metadata.provider_id.as_str()))
        .bind(non_empty(metadata.provider.as_str()))
        .bind(metadata.poster_url.as_deref())
        .bind(metadata.overview.as_deref())
        .bind(metadata.year)
        .bind(metadata.content_rating.as_deref())
        .bind(now)
        .execute(&mut self.conn)
        .await?;
        self.replace_translations(
            "show",
            show_id.as_str(),
            &metadata.provider,
            &metadata.translations,
        )
        .await?;
        self.replace_alternate_titles("show", show_id.as_str(), &metadata.provider, metadata)
            .await?;

        // One batched lookup instead of a per-season round trip: the actor is the
        // single writer, so every query is serialized.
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
                self.replace_translations(
                    "season",
                    season.id.as_str(),
                    &metadata.provider,
                    &s.translations,
                )
                .await?;
            }
        }

        self.persist_scores(ScoreEntity::Show, show_id.as_str(), metadata)
            .await?;

        Ok(())
    }
    /// Prepare a show enrichment: update the show and seasons, write show-level
    /// provider metadata and mark the show as started. Episodes follow in
    /// bounded [`WriteCommand::EnrichShowEpisodes`] chunks, and gap rows are
    /// reconciled by [`WriteCommand::EnrichShowFinish`] only after all chunks
    /// succeed.
    pub(super) async fn execute_enrich_show_start(
        &mut self,
        show_id: ShowId,
        metadata: &ProviderMetadata,
        refresh: bool,
    ) -> Result<EnrichShowFullResult, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let mut result = EnrichShowFullResult::default();
        if refresh {
            let existing: Option<String> =
                sqlx::query_scalar("SELECT provider FROM tv_shows WHERE id = ?1")
                    .bind(show_id.as_str())
                    .fetch_optional(&mut self.conn)
                    .await?;
            if existing.as_deref() == Some("nfo") {
                return Ok(result);
            }
        }

        let backdrop_url = Self::best_backdrop_url(&metadata.images);
        let show_rows_updated = self
            .execute_generic_update(
                TableName::TvShows,
                &[
                    "title",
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
                    SqlValue::text(metadata.title.trim()),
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
        result.shows_updated = show_rows_updated;
        if show_rows_updated == 0 {
            return Ok(result);
        }

        // Show-level normalized scores (the entity the browse engine lists by).
        self.persist_scores(ScoreEntity::Show, show_id.as_str(), metadata)
            .await?;
        self.replace_translations(
            "show",
            show_id.as_str(),
            &metadata.provider,
            &metadata.translations,
        )
        .await?;
        self.replace_alternate_titles("show", show_id.as_str(), &metadata.provider, metadata)
            .await?;

        let by_number: std::collections::HashMap<i64, TvSeason> =
            tv_season::find_by_show_id(&mut self.conn, show_id.clone())
                .await?
                .into_iter()
                .map(|s| (s.season_number, s))
                .collect();
        for s in &metadata.seasons {
            replacement::checkpoint()?;
            if let Some(season) = by_number.get(&s.season_number) {
                // TVDb ships null season names for many shows, and a NULL name
                // left the show flagged unresolved forever — fall back to
                // "Season N".
                let season_name = s
                    .name
                    .as_deref()
                    .filter(|n| !n.trim().is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Season {}", s.season_number));
                self.execute_generic_update(
                    TableName::TvSeasons,
                    &[
                        "provider_id",
                        "poster_url",
                        "overview",
                        "name",
                        "year",
                        "air_date",
                        "updated_at",
                    ],
                    &[
                        SqlValue::opt_text(s.provider_id.as_deref()),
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
                self.replace_translations(
                    "season",
                    season.id.as_str(),
                    &metadata.provider,
                    &s.translations,
                )
                .await?;

                // Seasons are first-class: same registry capture as shows.
                self.insert_entity_provider_ids(
                    "season",
                    season.id.as_str(),
                    &metadata.provider,
                    s.provider_id.as_deref(),
                    &s.remote_ids,
                )
                .await?;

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

        // Direct inserts: the actor can't re-enter its own write handle.
        self.insert_entity_provider_ids(
            "show",
            show_id.as_str(),
            &metadata.provider,
            non_empty(metadata.provider_id.as_str()),
            &metadata.remote_ids,
        )
        .await?;

        // `media_item_trailers` is per media item; a show-level trailer has no
        // natural item key, so it gets its own table keyed by `tv_shows.id`.
        self.insert_trailers(
            TableName::TvShowTrailers,
            "show_id",
            show_id.as_str(),
            &metadata.provider,
            &metadata.trailers,
        )
        .await?;

        // Show-level artwork variants, keyed by `tv_shows.id`.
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

    /// Enrich one bounded chunk of a show's episodes. The caller sends chunks
    /// sequentially so high-priority writes can run between them. Gap rows are
    /// left untouched here and reconciled by `EnrichShowFinish`.
    pub(super) async fn execute_enrich_show_episodes(
        &mut self,
        show_id: ShowId,
        library_id: LibraryId,
        metadata: &ProviderMetadata,
        episodes: &[ShowEpisodeRef],
        refresh: bool,
        checked: Option<&CheckedEpisodes>,
    ) -> Result<u64, WriteError> {
        let mut selected = Vec::with_capacity(episodes.len());
        for ep_ref in episodes {
            let Some(season) = metadata.seasons.get(ep_ref.season_index) else {
                return Err(WriteError::InvalidCommand(format!(
                    "show enrichment chunk references missing season {}",
                    ep_ref.season_index
                )));
            };
            let Some(ep) = season.episodes.get(ep_ref.episode_index) else {
                return Err(WriteError::InvalidCommand(format!(
                    "show enrichment chunk references missing episode {}.{}",
                    ep_ref.season_index, ep_ref.episode_index
                )));
            };
            selected.push(ep);
        }
        if selected.is_empty() {
            return Ok(0);
        }

        let local_episodes =
            Self::local_show_episodes_for_chunk(&mut self.conn, &show_id, &library_id, &selected)
                .await?;
        let mut episodes_written = 0u64;

        for ep in selected {
            // Provider/local numbering mismatches are reported as gaps for the
            // admin, never guessed: only an exact `(season, episode)` match maps.
            let Some(local) = local_episodes.get(&(ep.season_number, ep.episode_number)) else {
                continue;
            };
            if let Some(files) = checked {
                let Some(file) = files.get(&local.id) else {
                    continue;
                };
                if file.protected
                    || file.path != local.path
                    || file.season_id.as_ref() != Some(&local.season_id)
                    || file.number != Some(local.episode_number)
                {
                    continue;
                }
            }
            let item_id = local.id.clone();
            if !refresh && local.unbound_user_title {
                // A verified local title can gain its first provider links
                // without becoming a provider-owned row or a counted write.
                self.write_episode_associations(&item_id, metadata, ep)
                    .await?;
            } else if self.write_episode(&item_id, metadata, ep, refresh).await? {
                episodes_written += 1;
            } else {
                continue;
            }
            self.write_genres(item_id.clone(), &metadata.provider, &metadata.genres)
                .await?;
            self.write_companies(item_id.clone(), &metadata.provider, &metadata.companies)
                .await?;
            self.write_cast(item_id.clone(), &metadata.provider, &metadata.cast)
                .await?;
            self.write_crew(item_id, &metadata.provider, &metadata.crew)
                .await?;
        }
        Ok(episodes_written)
    }

    pub(super) async fn write_episode(
        &mut self,
        item_id: &ItemId,
        metadata: &ProviderMetadata,
        ep: &ProviderEpisode,
        refresh: bool,
    ) -> Result<bool, WriteError> {
        let written = Self::upsert_episode_metadata_guarded(
            &mut self.conn,
            item_id.as_str(),
            &metadata.provider,
            ep,
            refresh,
            metadata.needs_review,
        )
        .await?;
        if !written {
            return Ok(false);
        }
        replacement::checkpoint()?;
        self.write_episode_associations(item_id, metadata, ep)
            .await?;
        Ok(true)
    }

    async fn write_episode_associations(
        &mut self,
        item_id: &ItemId,
        metadata: &ProviderMetadata,
        ep: &ProviderEpisode,
    ) -> Result<(), WriteError> {
        self.replace_translations(
            "episode",
            item_id.as_str(),
            &metadata.provider,
            &ep.translations,
        )
        .await?;

        // Episode ratings use the episode's own vote sample, not an
        // attention signal.
        replacement::checkpoint()?;
        let episode_scores = ProviderMetadata {
            provider: metadata.provider.clone(),
            vote_average: ep.vote_average,
            vote_count: ep.vote_count,
            ..Default::default()
        };
        self.persist_scores(ScoreEntity::Episode, item_id.as_str(), &episode_scores)
            .await?;
        replacement::checkpoint()?;

        self.insert_entity_provider_ids(
            "episode",
            item_id.as_str(),
            &metadata.provider,
            ep.provider_id.as_deref(),
            &ep.remote_ids,
        )
        .await?;

        // Stills are artwork variants too — one idempotent row per
        // (item, kind, url) so the image cache can serve Next-Up backdrops.
        replacement::checkpoint()?;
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
        Ok(())
    }

    /// Reconcile provider-only episode gaps after every episode chunk has
    /// committed. The delete and reinsert share one actor command/transaction,
    /// so a failed or interrupted earlier chunk never deletes existing rows.
    pub(super) async fn execute_enrich_show_finish(
        &mut self,
        show_id: ShowId,
        library_id: LibraryId,
        metadata: &ProviderMetadata,
    ) -> Result<u64, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let local_episodes =
            Self::local_show_episodes(&mut self.conn, &show_id, &library_id).await?;

        // Persist the provider-only episode gaps; Media Health combines this with
        // the live count of local episodes lacking metadata.
        let mut provider_gaps = Vec::new();
        for s in &metadata.seasons {
            for ep in &s.episodes {
                if !local_episodes.contains_key(&(ep.season_number, ep.episode_number)) {
                    provider_gaps.push(ep);
                }
            }
        }

        // Local files the provider's episode list doesn't cover keep NULL
        // metadata silently, so count and warn once per show.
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
                "show enrichment: {unmatched} local episode files have no provider episode — left unenriched"
            );
        }

        sqlx::query("DELETE FROM show_provider_episode_gaps WHERE show_id = ?1")
            .bind(show_id.as_str())
            .execute(&mut self.conn)
            .await?;
        if !provider_gaps.is_empty() {
            tracing::warn!(%show_id, count = provider_gaps.len(), "show enrichment: provider episodes without a local file (D3)");
        }
        for batch in provider_gaps.chunks(500) {
            replacement::checkpoint()?;
            let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT INTO show_provider_episode_gaps \
                     (show_id, season_number, episode_number, name, provider, updated_at) ",
            );
            query.push_values(batch, |mut row, ep| {
                row.push_bind(&show_id)
                    .push_bind(ep.season_number)
                    .push_bind(ep.episode_number)
                    .push_bind(ep.name.as_deref())
                    .push_bind(non_empty(metadata.provider.as_str()))
                    .push_bind(now);
            });
            query
                .push(
                    " ON CONFLICT(show_id, season_number, episode_number) DO UPDATE SET \
                     name = excluded.name, provider = excluded.provider, \
                     updated_at = excluded.updated_at",
                )
                .build()
                .execute(&mut self.conn)
                .await?;
        }

        Ok(provider_gaps.len() as u64)
    }

    async fn local_show_episodes_for_chunk(
        conn: &mut SqliteConnection,
        show_id: &ShowId,
        library_id: &LibraryId,
        episodes: &[&ProviderEpisode],
    ) -> Result<std::collections::HashMap<(i64, i64), LocalEpisode>, WriteError> {
        let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "SELECT ts.season_number, mi.episode_number, mi.id, mi.path, mi.season_id, \
             CASE WHEN mm.provider = 'user' AND mm.needs_review = 0 AND mm.provider_id IS NULL \
             THEN NOT EXISTS (SELECT 1 FROM provider_ids p \
                 WHERE p.entity_type = 'episode' AND p.entity_id = mi.id) ELSE 0 END AS unbound_user_title \
             FROM media_items mi JOIN tv_seasons ts ON ts.id = mi.season_id \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE ts.show_id = ",
        );
        query.push_bind(show_id.as_str());
        query.push(" AND mi.library_id = ");
        query.push_bind(library_id.as_str());
        query.push(" AND mi.missing_since IS NULL AND (");
        let mut first = true;
        for ep in episodes {
            if !first {
                query.push(" OR ");
            }
            first = false;
            query.push("(ts.season_number = ");
            query.push_bind(ep.season_number);
            query.push(" AND mi.episode_number = ");
            query.push_bind(ep.episode_number);
            query.push(")");
        }
        query.push(")");
        let rows: Vec<LocalEpisode> = query.build_query_as().fetch_all(conn).await?;
        Ok(rows
            .into_iter()
            .map(|row| ((row.season_number, row.episode_number), row))
            .collect())
    }

    async fn local_show_episodes(
        conn: &mut SqliteConnection,
        show_id: &ShowId,
        library_id: &LibraryId,
    ) -> Result<std::collections::HashMap<(i64, i64), ItemId>, WriteError> {
        // Scoped to this show: two shows in one library can both have an S1E1,
        // and an unscoped match would write one show's metadata onto the other's
        // files. One batched lookup, served by the tv_seasons(show_id) and
        // (season_id, episode_number) indexes, so it is O(episodes). Used once
        // by `EnrichShowFinish`; chunks use the scoped lookup above.
        sqlx::query_as(
            "SELECT ts.season_number, mi.episode_number, mi.id \
             FROM media_items mi JOIN tv_seasons ts ON ts.id = mi.season_id \
             WHERE ts.show_id = ?1 AND mi.library_id = ?2 AND mi.missing_since IS NULL",
        )
        .bind(show_id.clone())
        .bind(library_id.clone())
        .fetch_all(conn)
        .await?
        .into_iter()
        .map(|(s, e, id): (i64, i64, String)| {
            let item_id = ItemId::parse_str(&id)?;
            Ok::<_, WriteError>(((s, e), item_id))
        })
        .collect()
    }

    /// Full-show convenience path for direct actor tests. Production sends
    /// `EnrichShowStart`, bounded `EnrichShowEpisodes` chunks and
    /// `EnrichShowFinish` through the handle.
    #[cfg(test)]
    pub(super) async fn execute_enrich_show_full(
        &mut self,
        show_id: ShowId,
        library_id: LibraryId,
        metadata: &ProviderMetadata,
        refresh: bool,
    ) -> Result<EnrichShowFullResult, WriteError> {
        let mut result = self
            .execute_enrich_show_start(show_id.clone(), metadata, refresh)
            .await?;
        if result.shows_updated == 0 {
            return Ok(result);
        }
        let mut chunk = Vec::with_capacity(SHOW_ENRICH_CHUNK_EPISODES);
        for (season_index, season) in metadata.seasons.iter().enumerate() {
            for episode_index in 0..season.episodes.len() {
                chunk.push(ShowEpisodeRef {
                    season_index,
                    episode_index,
                });
                if chunk.len() == SHOW_ENRICH_CHUNK_EPISODES {
                    result.episodes_written += self
                        .execute_enrich_show_episodes(
                            show_id.clone(),
                            library_id.clone(),
                            metadata,
                            &std::mem::take(&mut chunk),
                            refresh,
                            None,
                        )
                        .await?;
                }
            }
        }
        if !chunk.is_empty() {
            result.episodes_written += self
                .execute_enrich_show_episodes(
                    show_id.clone(),
                    library_id.clone(),
                    metadata,
                    &chunk,
                    refresh,
                    None,
                )
                .await?;
        }
        self.execute_enrich_show_finish(show_id, library_id, metadata)
            .await?;
        Ok(result)
    }
    /// Upsert an episode's metadata only when the row is absent,
    /// `provider='fallback'`, or `needs_review=1` — never clobber a verified/NFO
    /// row or a user override.
    ///
    /// One statement: the conflict guard's `WHERE` makes a preserved row report 0
    /// rows affected, the existing row id is never replaced (overrides keep
    /// pointing at it), and `needs_review` is cleared on write because definitive
    /// show-tree data never needs review.
    pub(super) async fn upsert_episode_metadata_guarded(
        conn: &mut SqliteConnection,
        item_id: &str,
        provider: &str,
        ep: &ProviderEpisode,
        refresh: bool,
        needs_review: bool,
    ) -> Result<bool, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // Providers routinely ship unnamed episodes for non-English series (TVDb
        // `name` is null for many Arabic/Asian shows). The empty title is the
        // canonical "unnamed" marker: the DTO maps it to a null `title` and the UI
        // renders a localized "Episode N", so never bake an English display string
        // into the DB.

        let r = sqlx::query(
            "INSERT INTO media_metadata \
                 (id, media_item_id, title, year, runtime, overview, poster_url, provider, \
                  air_date, still_url, vote_average, vote_count, absolute_number, \
                  finale_type, production_code, episode_type, needs_review, created_at, updated_at, provider_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?21) \
             ON CONFLICT(media_item_id) DO UPDATE SET \
                 title=excluded.title, year=excluded.year, runtime=excluded.runtime, \
                 overview=excluded.overview, poster_url=excluded.poster_url, \
                 provider=excluded.provider, provider_id=excluded.provider_id, needs_review=excluded.needs_review, \
                 air_date=excluded.air_date, \
                 still_url=excluded.still_url, vote_average=excluded.vote_average, \
                 vote_count=excluded.vote_count, absolute_number=excluded.absolute_number, \
                 finale_type=excluded.finale_type, production_code=excluded.production_code, \
                 episode_type=excluded.episode_type, updated_at=excluded.updated_at \
                 WHERE provider IS NOT 'nfo' AND (needs_review = 1 OR provider = 'fallback' OR ?20)",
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
        // Provider's raw label (TMDb `episode_type`, else TVDb `finale_type`);
        // NULL when neither supplies one — never fabricate a value.
        .bind(ep.episode_type.as_deref().or(ep.finale_type.as_deref()))
        .bind(needs_review)
        .bind(now)
        .bind(now)
        .bind(refresh)
        .bind(ep.provider_id.as_deref())
        .execute(conn)
        .await?;
        Ok(r.rows_affected() > 0)
    }
    /// Upsert a filename-title fallback row, refreshing an absent row or one that
    /// is already a fallback. The conflict guard's `WHERE` makes a verified or
    /// provider row report 0 rows affected, so a failed re-enrichment can never
    /// turn verified metadata into `provider = 'fallback'`.
    pub(super) async fn execute_upsert_fallback_title(
        &mut self,
        item_id: &ItemId,
        title: &str,
        needs_review: bool,
    ) -> Result<u64, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let r = sqlx::query(
            "INSERT INTO media_metadata \
                 (id, media_item_id, title, provider, needs_review, created_at, updated_at) \
             VALUES (?1, ?2, ?3, 'fallback', ?4, ?5, ?5) \
             ON CONFLICT(media_item_id) DO UPDATE SET \
                 title = excluded.title, provider = excluded.provider, \
                 needs_review = excluded.needs_review, updated_at = excluded.updated_at \
                 WHERE provider = 'fallback'",
        )
        .bind(MediaMetadataId::new())
        .bind(item_id.as_str())
        .bind(title)
        .bind(needs_review)
        .bind(now)
        .execute(&mut self.conn)
        .await?;
        Ok(r.rows_affected())
    }
    /// Enrich one movie/music item with the full provider payload: extended
    /// metadata, provider ids, trailers and the genre/cast/crew joins, so it is a
    /// drop-in superset of the classic path.
    pub(super) async fn execute_enrich_item_full(
        &mut self,
        item_id: ItemId,
        metadata: &ProviderMetadata,
        library_type: &LibraryType,
        needs_review: bool,
        refresh: bool,
    ) -> Result<EnrichItemFullResult, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let mut result = EnrichItemFullResult::default();
        if refresh {
            let existing: Option<String> =
                sqlx::query_scalar("SELECT provider FROM media_metadata WHERE media_item_id = ?1")
                    .bind(item_id.as_str())
                    .fetch_optional(&mut self.conn)
                    .await?;
            if existing.as_deref() == Some("nfo") {
                return Ok(result);
            }
        }

        // Registry entity type: `provider_ids` CHECK allows 'movie' | 'episode';
        // music has no registry entity, so its ids are skipped.
        let entity_type: Option<&'static str> = match library_type {
            LibraryType::Movie => Some("movie"),
            LibraryType::Tv => Some("episode"),
            _ => None,
        };

        // `ON CONFLICT` preserves identity, and `metadata_overrides` (user edits)
        // is a separate table that is never touched here. The `WHERE` guard limits
        // refresh to absent/`needs_review`/`fallback` rows, so a verified title is
        // never clobbered.
        let backdrop_url = Self::best_backdrop_url(&metadata.images);
        // A provider can omit some external IDs on a partial refresh. Keep
        // omitted namespaces only while the direct match is unchanged.
        let mut aliases = std::collections::BTreeMap::<String, Vec<&str>>::new();
        if entity_type == Some("movie") {
            for remote in &metadata.remote_ids {
                if !remote.source.trim().is_empty() && !remote.id.trim().is_empty() {
                    aliases
                        .entry(remote.source.trim().to_ascii_lowercase())
                        .or_default()
                        .push(remote.id.trim());
                }
            }
        }
        let r = sqlx::query(
            "INSERT INTO media_metadata \
                 (id, media_item_id, title, year, runtime, overview, poster_url, \
                  backdrop_url, provider_id, provider, release_date, vote_average, vote_count, \
                  content_rating, needs_review, air_date, still_url, tagline, budget, \
                  revenue, status, original_language, original_country, created_at, updated_at, franchise_id, movie_match_evidence) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                     ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, \
                     CASE WHEN ?27 IS NOT NULL AND ?9 IS NOT NULL AND ?10 IS NOT NULL THEN \
                     json_object('provider', ?10, 'key', ?9, 'aliases', json(?27)) END) \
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
                 original_country = excluded.original_country, updated_at = excluded.updated_at, \
                 franchise_id = excluded.franchise_id, \
                 movie_match_evidence = CASE \
                    WHEN json_extract(movie_match_evidence, '$.provider') = excluded.provider \
                     AND json_extract(movie_match_evidence, '$.key') = excluded.provider_id \
                     AND excluded.movie_match_evidence IS NOT NULL \
                    THEN json_patch(movie_match_evidence, excluded.movie_match_evidence) \
                    ELSE excluded.movie_match_evidence END \
                 WHERE needs_review = 1 OR provider = 'fallback' \
                    OR (?28 AND (provider IS NULL OR provider <> 'nfo'))",
        )
        .bind(MediaMetadataId::new())
        .bind(item_id.clone())
        .bind(&metadata.title)
        .bind(metadata.year)
        .bind(metadata.runtime)
        .bind(metadata.overview.as_deref())
        .bind(metadata.poster_url.as_deref())
        .bind(backdrop_url.as_deref())
        .bind(non_empty(metadata.provider_id.as_str()))
        .bind(non_empty(metadata.provider.as_str()))
        .bind(metadata.release_date.as_deref())
        .bind(metadata.vote_average)
        .bind(metadata.vote_count)
        .bind(metadata.content_rating.as_deref())
        .bind(needs_review || metadata.needs_review)
        .bind(mariner_types::iso_date_to_epoch(
            metadata.release_date.as_deref(),
        )) // air_date ≈ release date.
        // A movie's still is meaningless (backdrops live in backdrop_url) and
        // this path has no episode still — keep it NULL.
        .bind(None::<&str>)
        .bind(metadata.tagline.as_deref())
        .bind(metadata.budget)
        .bind(metadata.revenue)
        .bind(metadata.status.as_deref())
        .bind(metadata.original_language.as_deref())
        .bind(metadata.original_country.as_deref())
        .bind(now)
        .bind(now)
        .bind(metadata.franchise_id.as_deref().and_then(non_empty))
        .bind((entity_type == Some("movie")).then_some(sqlx::types::Json(aliases)))
        .bind(refresh)
        .execute(&mut self.conn)
        .await?;
        let rows_affected = r.rows_affected();
        result.items_written = if refresh { rows_affected } else { 1 };
        // A rejected NFO takeover cannot attach its dependencies to a
        // different verified identity. Same-provider gap filling stays additive.
        if rows_affected == 0 && (refresh || metadata.provider == "nfo") {
            result.items_written = 0;
            return Ok(result);
        }

        // Artwork variants, idempotent on (media_item_id, kind, url); cache state
        // is untouched here.
        self.insert_images(
            TableName::MediaItemImages,
            "media_item_id",
            item_id.as_str(),
            &metadata.provider,
            &metadata.images,
        )
        .await?;

        if let Some(entity_type) = entity_type {
            self.replace_translations(
                entity_type,
                item_id.as_str(),
                &metadata.provider,
                &metadata.translations,
            )
            .await?;
            if entity_type == "movie" {
                self.replace_alternate_titles(
                    "movie",
                    item_id.as_str(),
                    &metadata.provider,
                    metadata,
                )
                .await?;
            }
        }

        // Music items have no registry entity (provider_ids CHECK), so they skip
        // this entirely.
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

        self.insert_trailers(
            TableName::MediaItemTrailers,
            "media_item_id",
            item_id.as_str(),
            &metadata.provider,
            &metadata.trailers,
        )
        .await?;

        // Same joins as the classic item path, so `EnrichItemFull` is a drop-in
        // superset (nothing is left behind when movie libraries route through it).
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
    /// `entity_type` must be one of the registry CHECK values ('movie' | 'show'
    /// | 'season' | 'episode' | 'person' | 'genre' | 'company'). Direct write —
    /// the actor can't re-enter its own handle.
    pub(super) async fn insert_entity_provider_ids(
        &mut self,
        entity_type: &str,
        entity_id: &str,
        provider: &str,
        provider_key: Option<&str>,
        remote_ids: &[ProviderRemoteId],
    ) -> Result<(), WriteError> {
        // One multi-row upsert: this runs per show/season/episode/person on the
        // single serial writer, where the per-row form would cost one statement
        // and one clock read per id.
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
                // Provider names are lowercased at the registry boundary (TVDb
                // "IMDB" vs TMDb "imdb"); keys are not, because EIDR ids are
                // case-significant.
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
}
