//! Person service — person list/detail with credit counts.

use crate::PersonId;
use crate::services::ServiceError;
use crate::services::viewer::Viewer;
use mariner_db::models::Person;
use mariner_db::models::error::ModelError;
use mariner_db::models::person::{self, PersonSort};
use sqlx::SqlitePool;

/// A person paired with their visible credit count — distinct titles, not
/// credit rows (an actor/director/writer on one movie counts once).
#[derive(Debug, Clone)]
pub struct PersonWithCount {
    pub person: Person,
    /// Number of distinct titles (items + TV shows) the viewer can see them in.
    pub credit_count: i64,
    /// Display-only localized names keyed by field/language.
    pub translations: mariner_db::models::metadata_translation::TranslationMap,
}

/// Person capability: list people and fetch one, each with their credit count.
#[derive(Clone)]
pub struct PersonService {
    pool: SqlitePool,
}

impl PersonService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// A page of people with their distinct visible title counts, plus the total
    /// for pagination. People with no visible credit are excluded.
    pub async fn list_paginated(
        &self,
        offset: i64,
        limit: i64,
        viewer: &Viewer,
        sort: PersonSort,
        roles: &[String],
    ) -> Result<(Vec<PersonWithCount>, i64), ServiceError> {
        let (people, total) = tokio::try_join!(
            person::find_paginated_by_credit_count(
                &self.pool,
                offset,
                limit,
                viewer.restriction(),
                viewer.allowed_libraries(),
                sort,
                roles,
            ),
            person::count_people_with_credits(
                &self.pool,
                viewer.restriction(),
                viewer.allowed_libraries(),
                roles,
            ),
        )?;
        let ids: Vec<String> = people.iter().map(|(p, _)| p.id.to_string()).collect();
        let mut translations =
            mariner_db::models::person_translation::find_for_persons(&self.pool, &ids).await?;
        Ok((
            people
                .into_iter()
                .map(|(person, credit_count)| {
                    let translations = translations
                        .remove(&person.id.to_string())
                        .unwrap_or_default();
                    PersonWithCount {
                        person,
                        credit_count,
                        translations,
                    }
                })
                .collect(),
            total,
        ))
    }

    /// Fetch a person with their visible credit count; no visible credit is
    /// reported as not found (the same no-leak rule as library and item detail).
    pub async fn get_by_id(
        &self,
        id: PersonId,
        viewer: &Viewer,
    ) -> Result<PersonWithCount, ServiceError> {
        let person = person::find_by_id(&self.pool, id.clone()).await?;
        let credit_count = person::count_unique_credits(
            &self.pool,
            id.clone(),
            viewer.restriction(),
            viewer.allowed_libraries(),
        )
        .await?;
        if credit_count == 0 {
            return Err(ModelError::PersonNotFound(id.to_string()).into());
        }
        let mut translations =
            mariner_db::models::person_translation::find_for_persons(&self.pool, &[id.to_string()])
                .await?;
        Ok(PersonWithCount {
            translations: translations.remove(&id.to_string()).unwrap_or_default(),
            person,
            credit_count,
        })
    }
}
