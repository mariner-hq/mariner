//! Person service — person list/detail with credit counts.

use crate::domain::PersonId;
use crate::models::person;
use crate::models::Person;
use crate::services::ServiceError;
use sqlx::SqlitePool;

/// A person paired with their total credit count (cast + crew).
#[derive(Debug, Clone)]
pub struct PersonWithCount {
    /// The person row.
    pub person: Person,
    /// Total number of credits (cast + crew) across all media items.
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

    /// Return all people ordered by name, each with their credit count.
    pub async fn list_all(&self) -> Result<Vec<PersonWithCount>, ServiceError> {
        let people = person::find_all(&self.pool).await?;
        let ids: Vec<PersonId> = people.iter().map(|p| p.id.clone()).collect();
        let counts = person::count_credits_by_people_batch(&self.pool, &ids).await?;

        Ok(people
            .into_iter()
            .map(|person| PersonWithCount {
                credit_count: counts.get(&person.id).copied().unwrap_or(0),
                person,
            })
            .collect())
    }

    /// Return a page of people ordered by credit count (descending), then
    /// name — the people page's browse order — each with their credit count.
    /// Returns the page plus the total person count for pagination.
    pub async fn list_paginated(
        &self,
        offset: i64,
        limit: i64,
    ) -> Result<(Vec<PersonWithCount>, i64), ServiceError> {
        let (people, total) = tokio::try_join!(
            person::find_paginated_by_credit_count(&self.pool, offset, limit),
            person::count_all(&self.pool),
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

    /// Fetch a single person with their credit count.
    pub async fn get_by_id(&self, id: PersonId) -> Result<PersonWithCount, ServiceError> {
        let person = person::find_by_id(&self.pool, id.clone()).await?;
        let credit_count = person::count_credits_by_person(&self.pool, id).await?;
        Ok(PersonWithCount {
            person,
            credit_count,
        })
    }
}
