//! WriteActor handlers — linkage.

use super::*;

impl WriteActor {
    pub(super) async fn write_tv_linkage(
        &mut self,
        item_id: ItemId,
        library_id: LibraryId,
        parsed: &ParsedFilename,
    ) -> Result<(), WriteError> {
        let show_name = mariner_types::normalize_name(&parsed.title);

        let show = match tv_show::find_by_title_and_library(
            &mut self.conn,
            &show_name,
            library_id.clone(),
        )
        .await?
        {
            Some(s) => s,
            None => {
                let now = crate::util::now_secs().map_err(|e| {
                    WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                })?;
                let id = ShowId::new();
                sqlx::query(
                    "INSERT INTO tv_shows (id, library_id, title, provider_id, provider, \
                         poster_url, overview, year, content_rating, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL, NULL, ?6, ?7)",
                )
                .bind(&id)
                .bind(&library_id)
                .bind(&parsed.title)
                .bind(None::<&str>)
                .bind(None::<&str>)
                .bind(now)
                .bind(now)
                .execute(&mut self.conn)
                .await?;
                TvShow {
                    id,
                    library_id,
                    title: parsed.title.clone(),
                    provider_id: None,
                    provider: None,
                    poster_url: None,
                    backdrop_url: None,
                    overview: None,
                    year: None,
                    content_rating: None,
                    status: None,
                    original_language: None,
                    original_country: None,
                    original_network: None,
                    first_aired: None,
                    last_aired: None,
                    next_aired: None,
                    average_runtime: None,
                    score: None,
                    mariner_score: None,
                    mariner_popularity: None,
                    created_at: now,
                    updated_at: now,
                }
            }
        };

        if let Some(season_number) = parsed.season {
            let season = match tv_season::find_by_show_id_and_season_number(
                &mut self.conn,
                show.id.clone(),
                season_number,
            )
            .await?
            {
                Some(s) => s,
                None => {
                    let now = crate::util::now_secs().map_err(|e| {
                        WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                    })?;
                    let season_id = SeasonId::new();
                    sqlx::query(
                        "INSERT INTO tv_seasons (id, show_id, season_number, provider_id, \
                             poster_url, overview, name, created_at, updated_at) \
                             VALUES (?1, ?2, ?3, ?4, NULL, NULL, NULL, ?5, ?6)",
                    )
                    .bind(&season_id)
                    .bind(show.id.clone())
                    .bind(season_number)
                    .bind(None::<&str>)
                    .bind(now)
                    .bind(now)
                    .execute(&mut self.conn)
                    .await?;
                    TvSeason {
                        id: season_id,
                        show_id: show.id.clone(),
                        season_number,
                        provider_id: None,
                        poster_url: None,
                        backdrop_url: None,
                        overview: None,
                        name: None,
                        year: None,
                        air_date: None,
                        created_at: now,
                        updated_at: now,
                    }
                }
            };

            for &episode_number in &parsed.episodes {
                let now = crate::util::now_secs().map_err(|e| {
                    WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                })?;
                // Inline link_to_season — the actor doesn't create nested transactions.
                sqlx::query(
                    "UPDATE media_items SET season_id = ?1, episode_number = ?2, updated_at = ?3 WHERE id = ?4",
                )
                .bind(season.id.clone())
                .bind(episode_number)
                .bind(now)
                .bind(item_id.clone())
                .execute(&mut self.conn)
                .await?;
            }
        }

        Ok(())
    }
    pub(super) async fn write_music_linkage(
        &mut self,
        item_id: ItemId,
        metadata: &ProviderMetadata,
        parsed: &ParsedFilename,
    ) -> Result<(), WriteError> {
        let artist_name: Option<String> = metadata
            .artist_credits
            .first()
            .map(|a| mariner_types::normalize_name(&a.name))
            .or_else(|| {
                parsed
                    .artist_hint
                    .as_ref()
                    .map(|n| mariner_types::normalize_name(n))
            });

        let Some(artist_name) = artist_name else {
            return Ok(());
        };

        let artist =
            match artist::find_by_name_case_insensitive(&mut self.conn, &artist_name).await? {
                Some(a) => a,
                None => {
                    let now = crate::util::now_secs().map_err(|e| {
                        WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                    })?;
                    let provider_id = metadata
                        .artist_credits
                        .first()
                        .and_then(|a| a.provider_id.clone());
                    let id = ArtistId::new();
                    sqlx::query(
                    "INSERT INTO artists (id, name, provider_id, provider, created_at, updated_at) \
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .bind(&id)
                .bind(&artist_name)
                .bind(provider_id.as_deref())
                .bind(Some(metadata.provider.as_str()))
                .bind(now)
                .bind(now)
                .execute(&mut self.conn)
                .await?;
                    Artist {
                        id,
                        name: artist_name,
                        provider_id,
                        provider: Some(metadata.provider.clone()),
                        created_at: now,
                        updated_at: now,
                    }
                }
            };

        let album_title = match &parsed.album_hint {
            Some(hint) => mariner_types::normalize_name(hint),
            None => return Ok(()),
        };

        let album = match album::find_by_artist_id_and_title(
            &mut self.conn,
            artist.id.clone(),
            &album_title,
        )
        .await?
        {
            Some(a) => a,
            None => {
                let now = crate::util::now_secs().map_err(|e| {
                    WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                })?;
                let album = NewAlbum::builder()
                    .artist_id(artist.id.clone())
                    .title(album_title)
                    .year(metadata.year)
                    .provider_id(None)
                    .created_at(now)
                    .updated_at(now)
                    .build()
                    .map_err(WriteError::Repository)?;
                // Inline album insert — the actor doesn't create nested transactions.
                let album_id = AlbumId::new();
                sqlx::query(
                    "INSERT INTO albums (id, artist_id, title, year, provider_id, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )
                .bind(&album_id)
                .bind(album.artist_id())
                .bind(album.title())
                .bind(album.year())
                .bind(album.provider_id())
                .bind(album.created_at())
                .bind(album.updated_at())
                .execute(&mut self.conn)
                .await?;
                // Return a simple struct with the id for further use.
                crate::models::album::Album {
                    id: album_id,
                    artist_id: album.artist_id().clone(),
                    title: album.title().to_string(),
                    year: album.year(),
                    provider_id: album.provider_id().map(|s| s.to_string()),
                    created_at: album.created_at(),
                    updated_at: album.updated_at(),
                }
            }
        };

        if let Some(track_number) = parsed.track_number {
            let now = crate::util::now_secs()
                .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
            // Inline link_to_album — the actor doesn't create nested transactions.
            sqlx::query(
                "UPDATE media_items SET album_id = ?1, track_number = ?2, updated_at = ?3 WHERE id = ?4",
            )
            .bind(album.id.clone())
            .bind(track_number)
            .bind(now)
            .bind(&item_id)
            .execute(&mut self.conn)
            .await?;
        }

        Ok(())
    }
    /// Write a movie/episode's genre tags, reconciling each genre to a `genres`
    /// row **by provider id** (id-first, then new) and recording observed genre
    /// provider ids in `provider_ids`. TMDb/TVDb use different genre numberings
    /// so cross-provider id-changing is rare — but same-provider id-reuse and
    /// per-provider id provenance still apply. When id-first misses, the
    /// normalized name ([`normalize_genre_name`]) dedups cross-provider
    /// spellings ("Science Fiction" ≡ "Science-Fiction") onto one row.
    pub(super) async fn write_genres(
        &mut self,
        item_id: ItemId,
        provider: &str,
        genres: &[ProviderGenre],
    ) -> Result<(), WriteError> {
        self.execute_generic_delete(
            TableName::GenreTags,
            &["media_item_id"],
            &[SqlValue::text(item_id.as_str())],
        )
        .await?;

        if genres.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        let members: Vec<GenreMember<'_>> = genres
            .iter()
            .map(|g| (g.name.as_str(), g.provider_id.as_deref(), &g.remote_ids[..]))
            .collect();
        let genre_ids = self.reconcile_genres(provider, &members).await?;

        // Tag the item in a single multi-row statement.
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT OR IGNORE INTO media_item_genres \
                 (id, media_item_id, genre_id, created_at) ",
        );
        qb.push_values(genre_ids.iter(), |mut b, genre_id| {
            b.push_bind(MediaItemGenreId::new())
                .push_bind(item_id.clone())
                .push_bind(genre_id.clone())
                .push_bind(now);
        });
        qb.build().execute(&mut self.conn).await?;

        Ok(())
    }
    /// Write a movie/episode's cast credits, reconciling each person to a
    /// `people` row **by provider id** (id-first, then new) and recording every
    /// observed person id in `provider_ids`. Re-runs of the same provider or a
    /// different provider carrying the same IMDb id reuse the same person row.
    pub(super) async fn write_cast(
        &mut self,
        item_id: ItemId,
        provider: &str,
        cast: &[ProviderCastMember],
    ) -> Result<(), WriteError> {
        self.execute_generic_delete(
            TableName::MediaItemCast,
            &["media_item_id"],
            &[SqlValue::text(item_id.as_str())],
        )
        .await?;

        if cast.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // Reconcile each cast member to a person id (id-first, then new),
        // preserving member order so billing_order stays correct.
        let members: Vec<PersonMember<'_>> = cast
            .iter()
            .map(|c| {
                (
                    c.name.as_str(),
                    c.provider_id.as_deref(),
                    c.image_url.as_deref(),
                    &c.remote_ids[..],
                )
            })
            .collect();
        let person_ids = self.reconcile_people(provider, &members).await?;

        // Tag the item in a single multi-row statement, preserving billing order.
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT OR IGNORE INTO media_item_cast \
                 (id, media_item_id, person_id, character_name, billing_order, created_at) ",
        );
        qb.push_values(
            cast.iter().zip(&person_ids),
            |mut b, (member, person_id)| {
                b.push_bind(MediaItemCastId::new())
                    .push_bind(item_id.clone())
                    .push_bind(person_id.clone())
                    .push_bind(member.character.clone())
                    .push_bind(member.order)
                    .push_bind(now);
            },
        );
        qb.build().execute(&mut self.conn).await?;

        Ok(())
    }
    /// Write a movie/episode's crew credits, reconciling each person to a
    /// `people` row **by provider id** (id-first, then new) and recording every
    /// observed person id in `provider_ids`. See [`Self::reconcile_people`].
    pub(super) async fn write_crew(
        &mut self,
        item_id: ItemId,
        provider: &str,
        crew: &[ProviderCrewMember],
    ) -> Result<(), WriteError> {
        self.execute_generic_delete(
            TableName::MediaItemCrew,
            &["media_item_id"],
            &[SqlValue::text(item_id.as_str())],
        )
        .await?;

        if crew.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        let members: Vec<PersonMember<'_>> = crew
            .iter()
            .map(|c| {
                (
                    c.name.as_str(),
                    c.provider_id.as_deref(),
                    c.image_url.as_deref(),
                    &c.remote_ids[..],
                )
            })
            .collect();
        let person_ids = self.reconcile_people(provider, &members).await?;

        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT OR IGNORE INTO media_item_crew \
                 (id, media_item_id, person_id, job, created_at) ",
        );
        qb.push_values(
            crew.iter().zip(&person_ids),
            |mut b, (member, person_id)| {
                b.push_bind(MediaItemCrewId::new())
                    .push_bind(item_id.clone())
                    .push_bind(person_id.clone())
                    .push_bind(member.job.clone())
                    .push_bind(now);
            },
        );
        qb.build().execute(&mut self.conn).await?;

        Ok(())
    }

    // ── Provider-id reconcile helpers (id-first, no name matching) ────────
    /// Reconcile a batch of people (distilled to [`PersonMember`]) to
    /// `people` row ids **by provider id**, then new. For each
    /// distinct person: ask the `provider_ids` registry (own provider id + any
    /// remote ids, e.g. the shared IMDb id) whether an existing `people` row
    /// already claims any of them; reuse that row — a human appearing under two
    /// spellings from two providers sharing an IMDb id collapses to one row.
    /// Only when no id matches do we insert a NEW person, and afterwards every
    /// observed id is seeded into the registry under the resolved row. Returns
    /// one `PersonId` per input element, in order.
    pub(super) async fn reconcile_people(
        &mut self,
        provider: &str,
        members: &[PersonMember<'_>],
    ) -> Result<Vec<PersonId>, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // One batched registry lookup for the whole batch — instead of a
        // per-member OR-chain query — covering every candidate id across all
        // members, mapped back by (provider, key). Provider sources are
        // lowercased to match the insert-side normalization (H1).
        let mut all_candidates: Vec<(String, String)> = Vec::new();
        for (_, pid, _, remote_ids) in members {
            if let Some(p) = pid {
                all_candidates.push((provider.to_ascii_lowercase(), (*p).to_owned()));
            }
            for r in *remote_ids {
                all_candidates.push((r.source.to_ascii_lowercase(), r.id.clone()));
            }
        }
        let claimed = crate::models::provider_id::find_entity_ids_with_keys_on(
            &mut self.conn,
            crate::models::provider_id::ProviderIdEntity::Person,
            &all_candidates,
        )
        .await?;

        let mut person_ids: Vec<PersonId> = Vec::with_capacity(members.len());
        let mut id_by_key: std::collections::HashMap<String, PersonId> =
            std::collections::HashMap::new();
        let mut new_rows: Vec<(PersonId, String, Option<String>, Option<String>)> = Vec::new();

        for (i, (name, pid, image, remote_ids)) in members.iter().enumerate() {
            let key: String = match pid {
                Some(p) => (*p).to_owned(),
                // Unkeyed member: the batch-relative index keeps the lookup key
                // unique within THIS batch, but it is not stable across runs —
                // two same-name cast members with no id each get their own row.
                None => format!("anon-{i}"),
            };
            let resolved = if let Some(existing) = id_by_key.get(&key) {
                existing.clone()
            } else {
                let mut candidates: Vec<(String, String)> = Vec::new();
                if let Some(p) = pid {
                    candidates.push((provider.to_ascii_lowercase(), (*p).to_owned()));
                }
                for r in *remote_ids {
                    candidates.push((r.source.to_ascii_lowercase(), r.id.clone()));
                }
                // Reuse the first row that already claims any of the candidate
                // ids (deterministic — the batched lookup is ORDER BY entity_id).
                let existing_id = candidates
                    .iter()
                    .find_map(|(p, k)| claimed.get(&(p.clone(), k.clone())).cloned());
                let resolved = match existing_id {
                    Some(id) => PersonId::parse_str(&id)?,
                    None => {
                        let new = PersonId::new();
                        new_rows.push((
                            new.clone(),
                            (*name).to_owned(),
                            pid.map(str::to_owned),
                            image.map(str::to_owned),
                        ));
                        new
                    }
                };
                self.insert_entity_provider_ids(
                    "person",
                    resolved.as_str(),
                    provider,
                    *pid,
                    remote_ids,
                )
                .await?;
                id_by_key.insert(key, resolved.clone());
                resolved
            };
            person_ids.push(resolved);
        }

        if !new_rows.is_empty() {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT INTO people \
                     (id, name, provider_id, headshot_url, created_at, updated_at) ",
            );
            qb.push_values(
                new_rows.iter(),
                |mut b, (id, name, provider_id, headshot_url)| {
                    b.push_bind(id.clone())
                        .push_bind(name.clone())
                        .push_bind(provider_id.clone())
                        .push_bind(headshot_url.clone())
                        .push_bind(now)
                        .push_bind(now);
                },
            );
            qb.build().execute(&mut self.conn).await?;
        }

        // Headshot rows + the people fast-path column:
        // every member that carries an image URL gets a `people_images` row —
        // the cache index for the people headshot route — and
        // `people.headshot_url` is refreshed, including REUSED people, whose
        // rows the new-person insert above never touches (a person can gain
        // a headshot on a later enrichment from another provider). Prune the
        // stale rows, then one insert + one refresh statement, skipped when
        // no member has an image.
        let headshots: Vec<(PersonId, &str)> = members
            .iter()
            .zip(&person_ids)
            .filter_map(|((_, _, image, _), person_id)| {
                image.as_deref().map(|url| (person_id.clone(), url))
            })
            .collect();
        if !headshots.is_empty() {
            // Replace-per-person semantics for the single headshot kind: prune
            // rows whose URL is NOT in this harvest BEFORE the upsert below, so
            // `find_best_person_kind` can never keep serving an outdated photo
            // while `people.headshot_url` points at the new one — the cache
            // route and the DTO fast-path must agree. Rows whose URL is
            // unchanged survive, preserving their row id + cached bytes (and
            // pre-existing duplicates from older runs self-heal). One statement
            // via a VALUES CTE + EXISTS (no UPDATE... FROM, so it runs on
            // SQLite < 3.33 too).
            let mut prune = sqlx::QueryBuilder::<sqlx::Sqlite>::new("WITH nh(person_id, url) AS (");
            prune.push_values(headshots.iter(), |mut b, (person_id, url)| {
                b.push_bind(person_id.as_str()).push_bind(*url);
            });
            prune.push(
                ") DELETE FROM people_images \
                 WHERE kind = 'headshot' AND EXISTS ( \
                     SELECT 1 FROM nh \
                     WHERE nh.person_id = people_images.person_id \
                       AND nh.url != people_images.url)",
            );
            prune.build().execute(&mut self.conn).await?;

            let images: Vec<ProviderImage> = headshots
                .iter()
                .map(|(_, url)| ProviderImage::new(*url, "headshot"))
                .collect();
            let rows: Vec<(String, &ProviderImage)> = headshots
                .iter()
                .zip(&images)
                .map(|((person_id, _), img)| (person_id.to_string(), img))
                .collect();
            self.insert_images_per_owner(TableName::PeopleImages, "person_id", provider, &rows)
                .await?;
            self.refresh_person_headshot_urls(&headshots).await?;
        }

        Ok(person_ids)
    }
    /// Refresh `people.headshot_url` (the DTO's read fast-path) for the
    /// headshotted persons above. One statement via a VALUES CTE; the
    /// `updated_at` guard skips rows whose value is unchanged, so
    /// re-enrichment never churns `updated_at` on no-op runs. Uses a scalar
    /// subquery instead of `UPDATE... FROM`, so it runs on system-linked
    /// SQLite < 3.33 too.
    pub(super) async fn refresh_person_headshot_urls(
        &mut self,
        headshots: &[(PersonId, &str)],
    ) -> Result<(), WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        // `push_values` emits the `VALUES` keyword + rows, so the prefix ends
        // at the CTE's open paren. `push_bind` appends its own `?`, so the
        // `updated_at` placeholder comes from the bind, not the raw SQL.
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new("WITH nh(id, url) AS (");
        qb.push_values(headshots.iter(), |mut b, (person_id, url)| {
            b.push_bind(person_id.as_str()).push_bind(*url);
        });
        qb.push(
            ") UPDATE people \
             SET headshot_url = (SELECT url FROM nh WHERE nh.id = people.id), \
                 updated_at = CASE \
                     WHEN headshot_url IS (SELECT url FROM nh WHERE nh.id = people.id) \
                     THEN updated_at ELSE ",
        );
        qb.push_bind(now);
        qb.push(
            " END \
             WHERE EXISTS (SELECT 1 FROM nh WHERE nh.id = people.id)",
        );
        qb.build().execute(&mut self.conn).await?;
        Ok(())
    }
    /// Reconcile a batch of genres to `genres` rows by provider id (see
    /// [`Self::reconcile_people`]), falling back to the DB-enforced unique genre
    /// **name** only when the id doesn't match. Unlike people/movies — where two
    /// entities can legitimately share a name — the `genres.name` column is
    /// UNIQUE, so reusing by name is safe and correct there. The fallback
    /// matches by **normalized** name ([`normalize_genre_name`]): TMDb and TVDb
    /// spell the same genre differently, so exact-name reuse alone would create
    /// duplicate genre rows across providers.
    pub(super) async fn reconcile_genres(
        &mut self,
        provider: &str,
        genres: &[GenreMember<'_>],
    ) -> Result<Vec<GenreId>, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // One batched registry lookup for the whole batch (see
        // [`Self::reconcile_people`]).
        let mut all_candidates: Vec<(String, String)> = Vec::new();
        for (_, gid, remote_ids) in genres {
            if let Some(g) = gid {
                all_candidates.push((provider.to_ascii_lowercase(), (*g).to_owned()));
            }
            for r in *remote_ids {
                all_candidates.push((r.source.to_ascii_lowercase(), r.id.clone()));
            }
        }
        let claimed = crate::models::provider_id::find_entity_ids_with_keys_on(
            &mut self.conn,
            crate::models::provider_id::ProviderIdEntity::Genre,
            &all_candidates,
        )
        .await?;

        let mut genre_ids: Vec<GenreId> = Vec::with_capacity(genres.len());
        let mut id_by_key: std::collections::HashMap<String, GenreId> =
            std::collections::HashMap::new();
        // Genres resolved so far in this batch, keyed by normalized name — the
        // cross-provider dedup path (see the doc comment).
        let mut id_by_norm: std::collections::HashMap<String, GenreId> =
            std::collections::HashMap::new();
        // Lazily loaded (id, name) of every existing genre: the table is small
        // (hundreds of rows), so one full read per batch beats N exact-name
        // queries and lets the normalized match run in Rust.
        let mut db_norm: Option<std::collections::HashMap<String, GenreId>> = None;
        let mut new_rows: Vec<(GenreId, String)> = Vec::new();

        for (name, gid, remote_ids) in genres {
            let key: String = match gid {
                Some(g) => (*g).to_owned(),
                None => (*name).to_owned(),
            };
            let resolved = if let Some(existing) = id_by_key.get(&key) {
                existing.clone()
            } else {
                let mut candidates: Vec<(String, String)> = Vec::new();
                if let Some(g) = gid {
                    candidates.push((provider.to_ascii_lowercase(), (*g).to_owned()));
                }
                for r in *remote_ids {
                    candidates.push((r.source.to_ascii_lowercase(), r.id.clone()));
                }
                let existing_id = candidates
                    .iter()
                    .find_map(|(p, k)| claimed.get(&(p.clone(), k.clone())).cloned());
                let resolved = match existing_id {
                    Some(id) => GenreId::parse_str(&id)?,
                    None => {
                        // Id-first missed: reuse by normalized name (the column
                        // is UNIQUE, so this is unambiguous) — either one seen
                        // earlier in this batch or already in the DB. TMDb and
                        // TVDb spell the same genre differently ("Science
                        // Fiction" vs "Science-Fiction"), so exact-name reuse
                        // alone would duplicate genres across providers.
                        let norm = normalize_genre_name(name);
                        let by_norm = match id_by_norm.get(&norm) {
                            Some(g) => Some(g.clone()),
                            None => {
                                if db_norm.is_none() {
                                    let mut map = std::collections::HashMap::new();
                                    for (id, n) in sqlx::query_as::<_, (String, String)>(
                                        "SELECT id, name FROM genres",
                                    )
                                    .fetch_all(&mut self.conn)
                                    .await?
                                    {
                                        map.insert(
                                            normalize_genre_name(&n),
                                            GenreId::parse_str(&id)?,
                                        );
                                    }
                                    db_norm = Some(map);
                                }
                                db_norm.as_ref().and_then(|m| m.get(&norm)).cloned()
                            }
                        };
                        match by_norm {
                            Some(genre_id) => {
                                id_by_norm.insert(norm.clone(), genre_id.clone());
                                genre_id
                            }
                            None => {
                                let new = GenreId::new();
                                id_by_norm.insert(norm.clone(), new.clone());
                                new_rows.push((new.clone(), (*name).to_owned()));
                                new
                            }
                        }
                    }
                };
                self.insert_entity_provider_ids(
                    "genre",
                    resolved.as_str(),
                    provider,
                    *gid,
                    remote_ids,
                )
                .await?;
                id_by_key.insert(key, resolved.clone());
                resolved
            };
            genre_ids.push(resolved);
        }

        if !new_rows.is_empty() {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT INTO genres (id, name, created_at, updated_at) ",
            );
            qb.push_values(new_rows.iter(), |mut b, (id, name)| {
                b.push_bind(id.clone())
                    .push_bind(name.clone())
                    .push_bind(now)
                    .push_bind(now);
            });
            qb.build().execute(&mut self.conn).await?;
        }

        Ok(genre_ids)
    }
    /// Reconcile a batch of companies to `companies` rows by provider id
    /// (id-first, then new), seeding `provider_ids`. Returns one `CompanyId` per
    /// input element in order.
    pub(super) async fn reconcile_companies(
        &mut self,
        provider: &str,
        companies: &[CompanyMember<'_>],
    ) -> Result<Vec<CompanyId>, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // One batched registry lookup for the whole batch (see
        // [`Self::reconcile_people`]). Companies have no cross-provider id, so
        // the only candidate is the provider's own company id; a provider that
        // omits it gets a fresh row per run (deliberate — `companies.name` is
        // NOT unique, so name reuse could merge two different companies).
        let mut all_candidates: Vec<(String, String)> = Vec::new();
        for (_, cid, _) in companies {
            if let Some(c) = cid {
                all_candidates.push((provider.to_ascii_lowercase(), (*c).to_owned()));
            }
        }
        let claimed = crate::models::provider_id::find_entity_ids_with_keys_on(
            &mut self.conn,
            crate::models::provider_id::ProviderIdEntity::Company,
            &all_candidates,
        )
        .await?;

        let mut company_ids: Vec<CompanyId> = Vec::with_capacity(companies.len());
        let mut id_by_key: std::collections::HashMap<String, CompanyId> =
            std::collections::HashMap::new();
        let mut new_rows: Vec<(CompanyId, String, Option<String>, Option<String>)> = Vec::new();

        for (name, cid, slug) in companies {
            let key: String = match cid {
                Some(c) => (*c).to_owned(),
                None => (*name).to_owned(),
            };
            let resolved = if let Some(existing) = id_by_key.get(&key) {
                existing.clone()
            } else {
                let candidates: Vec<(String, String)> = match cid {
                    Some(c) => vec![(provider.to_ascii_lowercase(), (*c).to_owned())],
                    None => vec![],
                };
                let existing_id = candidates
                    .iter()
                    .find_map(|(p, k)| claimed.get(&(p.clone(), k.clone())).cloned());
                let resolved = match existing_id {
                    Some(id) => CompanyId::parse_str(&id)?,
                    None => {
                        let new = CompanyId::new();
                        new_rows.push((
                            new.clone(),
                            (*name).to_owned(),
                            cid.map(|c| (*c).to_owned()),
                            slug.map(|s| (*s).to_owned()),
                        ));
                        new
                    }
                };
                let company_key: Option<&str> = match cid {
                    Some(c) => Some(*c),
                    None => None,
                };
                self.insert_entity_provider_ids(
                    "company",
                    resolved.as_str(),
                    provider,
                    company_key,
                    &[],
                )
                .await?;
                id_by_key.insert(key, resolved.clone());
                resolved
            };
            company_ids.push(resolved);
        }

        if !new_rows.is_empty() {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT INTO companies \
                     (id, name, provider_id, slug, created_at, updated_at) ",
            );
            qb.push_values(new_rows.iter(), |mut b, (id, name, cid, slug)| {
                b.push_bind(id.clone())
                    .push_bind(name.clone())
                    .push_bind(cid.clone())
                    .push_bind(slug.clone())
                    .push_bind(now)
                    .push_bind(now);
            });
            qb.build().execute(&mut self.conn).await?;
        }

        Ok(company_ids)
    }
    /// Write a movie/episode's production companies, reconciling each to a
    /// `companies` row by provider id and recording the provider id in
    /// `provider_ids`. Seed first-class company storage instead of dropping it.
    pub(super) async fn write_companies(
        &mut self,
        item_id: ItemId,
        provider: &str,
        companies: &[ProviderCompany],
    ) -> Result<(), WriteError> {
        self.execute_generic_delete(
            TableName::MediaItemCompanies,
            &["media_item_id"],
            &[SqlValue::text(item_id.as_str())],
        )
        .await?;

        if companies.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        let members: Vec<CompanyMember<'_>> = companies
            .iter()
            .map(|c| (c.name.as_str(), c.provider_id.as_deref(), c.slug.as_deref()))
            .collect();
        let company_ids = self.reconcile_companies(provider, &members).await?;

        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT OR IGNORE INTO media_item_companies \
                 (id, media_item_id, company_id, created_at) ",
        );
        qb.push_values(company_ids.iter(), |mut b, company_id| {
            b.push_bind(MediaItemCompanyId::new())
                .push_bind(item_id.clone())
                .push_bind(company_id.clone())
                .push_bind(now);
        });
        qb.build().execute(&mut self.conn).await?;

        Ok(())
    }

    // ── Reply helpers ──────────────────────────────────────────────────────
}
