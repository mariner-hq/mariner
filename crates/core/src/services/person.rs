//! Person service — person list/detail with credit counts.

use crate::services::viewer::Viewer;
use crate::services::ServiceError;
use crate::PersonId;
use mariner_db::models::error::ModelError;
use mariner_db::models::person::{self, PersonSort};
use mariner_db::models::Person;
use sqlx::SqlitePool;

/// A person paired with their visible credit count — distinct titles, not
/// credit rows (a person who is actor, director, and writer on one movie
/// counts once).
#[derive(Debug, Clone)]
pub struct PersonWithCount {
    /// The person row.
    pub person: Person,
    /// Number of distinct titles (non-episode items + TV shows) the viewer can
    /// see this person credited on.
    pub credit_count: i64,
}

/// Person capability: list all people and fetch a single person, each with
/// their credit count.
#[derive(Clone)]
pub struct PersonService {
    pool: SqlitePool,
}

impl PersonService {
    /// Create a person service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Return a page of people in the requested order, each with their count
    /// of distinct visible titles. People with no visible credit are excluded.
    /// Returns the page plus the total number of such people for pagination.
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
        Ok((
            people
                .into_iter()
                .map(|(person, credit_count)| PersonWithCount {
                    person,
                    credit_count,
                })
                .collect(),
            total,
        ))
    }

    /// Fetch a single person with their visible credit count.
    ///
    /// A person with no credit the viewer may see is reported as not found —
    /// the same no-existence-leak rule the library and item detail paths use.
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
        Ok(PersonWithCount {
            person,
            credit_count,
        })
    }
}
