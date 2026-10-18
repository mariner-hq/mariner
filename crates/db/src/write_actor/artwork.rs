//! WriteActor handlers — provider artwork and trailers.
//!
//! The provider-returned secondary assets: image variants, trailers, and the
//! backdrop-selection helper. These write the per-owner asset tables (their
//! column shapes match; only the owner key column differs) and are the only
//! writer of those tables. Kept apart from the metadata/enrichment handlers so
//! the enrichment orchestration does not also own artwork assembly.

use super::*;

impl WriteActor {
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
