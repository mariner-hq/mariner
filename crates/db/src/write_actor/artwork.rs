//! Provider-returned artwork and trailers: the only writer of the per-owner asset
//! tables, which share one column shape and differ only by the owner key.

use super::*;

impl WriteActor {
    /// Upsert trailers into one of the three owner-keyed trailer tables, all
    /// entries in one multi-row upsert (conflict on
    /// `(owner, provider, provider_key)`) rather than one statement per trailer
    /// on the serial writer. `runtime` has no storage column.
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

    /// Upsert image variants into one of the four owner-keyed image tables, all
    /// entries in one multi-row upsert (conflict on `(owner, kind, url)`). Cache
    /// columns (`content_type`/`cached_at`/`cached_size`) are deliberately
    /// untouched: they belong to the image-cache lifecycle, not enrichment.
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

    /// Multi-owner form: each row carries its own owner id, needed for one
    /// `people_images` row per person in a single statement.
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
        // `sort` is re-enumerated from provider order on every harvest — fine
        // while it carries no user meaning; revisit if it becomes a preference.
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

    /// Highest-scored backdrop, then highest-resolution; the poster URL is
    /// written separately and stays the universal fallback.
    pub(super) fn best_backdrop_url(images: &[ProviderImage]) -> Option<String> {
        images
            .iter()
            .filter(|i| i.image_type.as_deref() == Some("backdrop"))
            .max_by(|a, b| cmp_optional_f64(a.score, b.score).then(a.width.cmp(&b.width)))
            .map(|i| i.url.clone())
    }
}
