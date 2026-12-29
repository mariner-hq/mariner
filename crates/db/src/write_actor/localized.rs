use super::*;

impl WriteActor {
    /// Replace one entity's localized display fields (display-only; never
    /// identity). Unknown languages/fields and empty values are dropped.
    ///
    /// An empty/invalid incoming list is a no-op: a failed or translation-less
    /// provider refresh must never erase translations another source stored.
    /// Non-empty lists delete only rows this provider currently owns and then
    /// write one canonical value per `(entity, language, field)` cell; when two
    /// providers supply the same cell, the latest writer wins and `source`
    /// records that contributor (the cell is not duplicated per provider).
    pub(super) async fn replace_translations(
        &mut self,
        entity_type: &str,
        entity_id: &str,
        provider: &str,
        translations: &[ProviderTranslation],
    ) -> Result<(), WriteError> {
        let valid: Vec<(String, String, String)> = translations
            .iter()
            .filter_map(|t| {
                let language = mariner_types::normalize_language(&t.language)?;
                if !mariner_types::is_supported_metadata_language(&language)
                    || !matches!(t.field.as_str(), "title" | "name" | "overview" | "tagline")
                {
                    return None;
                }
                let value = t.value.trim();
                if value.is_empty() {
                    return None;
                }
                Some((language, t.field.clone(), value.to_owned()))
            })
            .collect();
        if valid.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        sqlx::query(
            "DELETE FROM metadata_translations \
             WHERE entity_type = ?1 AND entity_id = ?2 AND source = ?3",
        )
        .bind(entity_type)
        .bind(entity_id)
        .bind(provider)
        .execute(&mut self.conn)
        .await?;
        for (language, field, value) in valid {
            replacement::checkpoint()?;
            let normalized = mariner_types::normalize_name(&value);
            sqlx::query(
                "INSERT INTO metadata_translations \
                     (entity_type, entity_id, language, field, value, normalized_value, source, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
                 ON CONFLICT(entity_type, entity_id, language, field) DO UPDATE SET \
                     value = excluded.value, normalized_value = excluded.normalized_value, \
                     source = excluded.source, updated_at = excluded.updated_at",
            )
            .bind(entity_type)
            .bind(entity_id)
            .bind(&language)
            .bind(&field)
            .bind(&value)
            .bind(normalized)
            .bind(provider)
            .bind(now)
            .bind(now)
            .execute(&mut self.conn)
            .await?;
        }
        Ok(())
    }

    /// Replace the provider's alternate/translated titles for a movie or show,
    /// plus derived romanizations for non-Latin titles so local search finds
    /// them from either script.
    pub(super) async fn replace_alternate_titles(
        &mut self,
        entity_type: &str,
        entity_id: &str,
        provider: &str,
        metadata: &ProviderMetadata,
    ) -> Result<(), WriteError> {
        let primary_title = metadata.title.as_str();
        let original_language = metadata.original_language.as_deref();
        let alternates = metadata.alternate_titles.as_slice();
        let translations = metadata.translations.as_slice();
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let translit_source = format!("{provider}:transliteration");
        sqlx::query(
            "DELETE FROM alternate_titles \
             WHERE entity_type = ?1 AND entity_id = ?2 AND source IN (?3, ?4)",
        )
        .bind(entity_type)
        .bind(entity_id)
        .bind(provider)
        .bind(&translit_source)
        .execute(&mut self.conn)
        .await?;

        let mut rows: Vec<(String, String)> = Vec::new(); // (language, title)
        let primary_language = metadata
            .title_language
            .as_deref()
            .and_then(mariner_types::normalize_language)
            .unwrap_or_else(|| "en".to_owned());
        if !primary_title.trim().is_empty() {
            rows.push((primary_language.clone(), primary_title.trim().to_owned()));
        }
        // The provider's original-language title is kept even when that
        // language is outside the six supported display languages.
        if let Some(original_title) = metadata
            .original_title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            let language = original_language
                .and_then(mariner_types::normalize_language)
                .unwrap_or_else(|| primary_language.clone());
            rows.push((language, original_title.to_owned()));
        }
        for t in translations {
            if !matches!(t.field.as_str(), "title" | "name") {
                continue;
            }
            let Some(language) = mariner_types::normalize_language(&t.language) else {
                continue;
            };
            if !mariner_types::is_supported_metadata_language(&language) {
                continue;
            }
            let title = t.value.trim();
            if !title.is_empty() {
                rows.push((language, title.to_owned()));
            }
        }
        for a in alternates {
            let title = a.title.trim();
            if title.is_empty() {
                continue;
            }
            let Some(language) = a
                .language
                .as_deref()
                .and_then(mariner_types::normalize_language)
                .filter(|l| mariner_types::is_supported_metadata_language(l))
            else {
                continue;
            };
            rows.push((language, title.to_owned()));
        }

        for (language, title) in rows {
            replacement::checkpoint()?;
            let normalized = mariner_types::normalize_name(&title);
            if normalized.is_empty() {
                continue;
            }
            sqlx::query(
                "INSERT OR IGNORE INTO alternate_titles \
                     (entity_type, entity_id, source, language, title, normalized_title, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )
            .bind(entity_type)
            .bind(entity_id)
            .bind(provider)
            .bind(&language)
            .bind(&title)
            .bind(&normalized)
            .bind(now)
            .bind(now)
            .execute(&mut self.conn)
            .await?;

            if mariner_types::has_non_latin_script(&title)
                && let Some(romanized) = mariner_types::romanize_checked(&title)
                    .map(|value| mariner_types::normalize_name(&value))
                && !romanized.is_empty()
                && romanized != normalized
            {
                sqlx::query(
                    "INSERT OR IGNORE INTO alternate_titles \
                         (entity_type, entity_id, source, language, title, normalized_title, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                )
                .bind(entity_type)
                .bind(entity_id)
                .bind(&translit_source)
                .bind(&language)
                .bind(&romanized)
                .bind(&romanized)
                .bind(now)
                .bind(now)
                .execute(&mut self.conn)
                .await?;
            }
        }
        Ok(())
    }
    /// Replace one person's display-only localized names for this provider.
    /// Empty/invalid lists are a no-op, preserving other providers' rows.
    pub(super) async fn replace_person_translations(
        &mut self,
        person_id: &str,
        provider: &str,
        translations: &[ProviderTranslation],
    ) -> Result<(), WriteError> {
        let valid: Vec<(String, String)> = translations
            .iter()
            .filter_map(|t| {
                let language = mariner_types::normalize_language(&t.language)?;
                if !mariner_types::is_supported_metadata_language(&language) || t.field != "name" {
                    return None;
                }
                let value = t.value.trim();
                if value.is_empty() {
                    return None;
                }
                Some((language, value.to_owned()))
            })
            .collect();
        if valid.is_empty() {
            return Ok(());
        }
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        sqlx::query(
            "DELETE FROM person_translations \
             WHERE person_id = ?1 AND source = ?2",
        )
        .bind(person_id)
        .bind(provider)
        .execute(&mut self.conn)
        .await?;
        for (language, value) in valid {
            replacement::checkpoint()?;
            let normalized = mariner_types::normalize_name(&value);
            sqlx::query(
                "INSERT INTO person_translations \
                     (person_id, language, field, value, normalized_value, source, created_at, updated_at) \
                 VALUES (?1, ?2, 'name', ?3, ?4, ?5, ?6, ?7) \
                 ON CONFLICT(person_id, language, field) DO UPDATE SET \
                     value = excluded.value, normalized_value = excluded.normalized_value, \
                     source = excluded.source, updated_at = excluded.updated_at",
            )
            .bind(person_id)
            .bind(&language)
            .bind(&value)
            .bind(normalized)
            .bind(provider)
            .bind(now)
            .bind(now)
            .execute(&mut self.conn)
            .await?;
        }
        Ok(())
    }
}
