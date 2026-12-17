use super::*;

/// Search response: structured library entries plus a capped people list.
#[derive(Debug, Serialize, ToSchema)]
pub struct SearchResponse {
    /// Structured entries (movie | music | tv-with-seasons) matching by title
    /// or cast/crew name — paginated.
    #[schema(required)]
    pub items: Vec<LibraryItemResponse>,
    /// People whose name matches the query — capped, not paginated.
    #[schema(required)]
    pub people: Vec<PersonResponse>,
    /// Total number of matching entries (for pagination).
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
    /// A "did you mean" correction when the raw query matched nothing (single
    /// token typos only); the `items`/`people` above are already the corrected
    /// results, so the client can render the suggestion as a one-tap retry.
    pub suggestion: Option<String>,
}

impl SearchResponse {
    /// Build a search response from service-level results.
    pub fn from_result(result: SearchResult) -> Self {
        Self::from_result_localized(result, "en")
    }

    pub fn from_result_localized(result: SearchResult, locale: &str) -> Self {
        let items: Vec<LibraryItemResponse> = result
            .entries
            .items
            .iter()
            .map(|entry| LibraryItemResponse::from_entry_localized(entry, locale))
            .collect();
        SearchResponse {
            items,
            people: result
                .people
                .iter()
                .map(|p| {
                    PersonResponse::from_person_localized(
                        &p.person,
                        p.credit_count,
                        &p.translations,
                        locale,
                    )
                })
                .collect(),
            total: result.entries.total,
            offset: result.entries.offset,
            limit: result.entries.limit,
            suggestion: result.suggestion,
        }
    }
}
