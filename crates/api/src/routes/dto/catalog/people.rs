use super::*;

/// Local cache route for a person's headshot — presence
/// in a DTO means "this person has a headshot", not "this is the origin URL";
/// the route serves cached bytes, fills itself on miss, or 302s to the
/// stored origin URL (same contract as item/show/season artwork).
pub(super) fn person_headshot_route(person_id: &PersonId) -> String {
    format!("/api/v1/people/{person_id}/images/headshot")
}

/// A person as exposed over the API — includes credit count for UI badges.
#[derive(Debug, Serialize, ToSchema)]
pub struct PersonResponse {
    pub id: String,
    pub name: String,
    pub provider_id: Option<String>,
    pub headshot_url: Option<String>,
    pub credit_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl PersonResponse {
    /// Build a localized `PersonResponse` from a domain person, credit count,
    /// and display-only name translations.
    pub fn from_person_localized(
        person: &Person,
        credit_count: i64,
        translations: &mariner_core::TranslationMap,
        locale: &str,
    ) -> Self {
        let mut response = Self::from_person(person, credit_count);
        if let Some(name) = mariner_core::localized_value(translations, "name", locale) {
            response.name = name.to_owned();
        }
        response
    }

    /// Build a `PersonResponse` from a domain person and their credit count.
    pub fn from_person(person: &Person, credit_count: i64) -> Self {
        PersonResponse {
            id: person.id.to_string(),
            name: person.name.clone(),
            provider_id: person.provider_id.clone(),
            headshot_url: person
                .headshot_url
                .clone()
                .map(|_| person_headshot_route(&person.id)),
            credit_count,
            created_at: person.created_at,
            updated_at: person.updated_at,
        }
    }
}

/// A paginated people list — the people page's browse surface.
#[derive(Debug, Serialize, ToSchema)]
pub struct PaginatedPeopleResponse {
    /// The people on this page, ordered by credit count (descending), then name.
    #[schema(required)]
    pub people: Vec<PersonResponse>,
    /// Total number of people across all pages.
    #[schema(required)]
    pub total: i64,
    /// Number of people skipped.
    #[schema(required)]
    pub offset: i64,
    /// Maximum people on this page.
    #[schema(required)]
    pub limit: i64,
}

impl PaginatedPeopleResponse {
    /// Build a paginated people response from service-level results.
    pub fn from_result(people: Vec<PersonResponse>, total: i64, offset: i64, limit: i64) -> Self {
        PaginatedPeopleResponse {
            people,
            total,
            offset,
            limit,
        }
    }
}
