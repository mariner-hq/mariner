//! Search service — local title/person-name search.

use crate::services::browse::{PaginatedLibraryResult, hydrate_union_entries};
use crate::services::person::PersonWithCount;
use crate::services::{ServiceError, Viewer};
use mariner_db::models::{media_item, person, tv_show};
use sqlx::SqlitePool;

/// People-search cap — the search page shows a fixed-size people section.
const PEOPLE_SEARCH_CAP: i64 = 20;

/// `suggestion` carries a "did you mean" correction when the raw query matched
/// nothing.
#[derive(Debug, Clone)]
pub struct SearchResult {
    pub entries: PaginatedLibraryResult,
    pub people: Vec<PersonWithCount>,
    pub suggestion: Option<String>,
}

/// Title/person-name substring matching with the same batch enrichment as
/// browse listings.
#[derive(Clone)]
pub struct SearchService {
    pool: SqlitePool,
}

impl SearchService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// When nothing matches, the single best token-level typo is corrected
    /// from the full-text vocabulary and the results carry a `suggestion`.
    /// An empty or whitespace-only query returns an empty result, not an error.
    pub async fn search(
        &self,
        query: &str,
        media_type: Option<&str>,
        offset: i64,
        limit: i64,
        viewer: &Viewer,
    ) -> Result<SearchResult, ServiceError> {
        let result = self
            .run_query(query, media_type, offset, limit, viewer)
            .await?;
        if result.entries.total > 0 || !result.people.is_empty() || query.trim().is_empty() {
            return Ok(result);
        }

        let Some(suggestion) = media_item::fuzzy_suggest(&self.pool, query).await? else {
            return Ok(result);
        };
        if suggestion.eq_ignore_ascii_case(query.trim()) {
            return Ok(result);
        }

        let mut corrected = self
            .run_query(&suggestion, media_type, offset, limit, viewer)
            .await?;
        // Only surface the suggestion when the corrected term matches content
        // this viewer may see; otherwise a typo could reveal restricted titles.
        if corrected.entries.total == 0 && corrected.people.is_empty() {
            return Ok(result);
        }
        corrected.suggestion = Some(suggestion);
        Ok(corrected)
    }

    /// Shared by the initial search and the corrected retry so they cannot drift.
    async fn run_query(
        &self,
        query: &str,
        media_type: Option<&str>,
        offset: i64,
        limit: i64,
        viewer: &Viewer,
    ) -> Result<SearchResult, ServiceError> {
        let restriction = viewer.restriction();
        let allowed = viewer.allowed_libraries();
        let viewer_id = viewer.user_id.clone();
        if query.trim().is_empty() {
            return Ok(SearchResult {
                entries: PaginatedLibraryResult {
                    items: Vec::new(),
                    total: 0,
                    offset,
                    limit,
                    next_cursor: None,
                },
                people: Vec::new(),
                suggestion: None,
            });
        }

        let search_shows = media_type.is_none() || media_type == Some("tv");

        // Sequential reads: search is a hot path and must not hold three pool
        // connections at once (the read budget is two, pool max four).
        let item_total =
            media_item::count_search_by_title(&self.pool, query, media_type, restriction, allowed)
                .await?;
        let show_total = if search_shows {
            tv_show::count_search_shows(&self.pool, query, restriction, allowed).await?
        } else {
            0
        };
        // People are scoped like media results, and the count is the same
        // distinct-title number the credits listing reports.
        let raw_people =
            person::search_by_name_like(&self.pool, query, PEOPLE_SEARCH_CAP, restriction, allowed)
                .await?;
        let person_ids: Vec<String> = raw_people.iter().map(|(p, _)| p.id.to_string()).collect();
        let mut person_translations =
            mariner_db::models::person_translation::find_for_persons(&self.pool, &person_ids)
                .await?;
        let people: Vec<PersonWithCount> = raw_people
            .into_iter()
            .map(|(person, credit_count)| {
                let translations = person_translations
                    .remove(&person.id.to_string())
                    .unwrap_or_default();
                PersonWithCount {
                    person,
                    credit_count,
                    translations,
                }
            })
            .collect();

        let matches = media_item::search_matches(
            &self.pool,
            query,
            media_type,
            restriction,
            allowed,
            offset,
            limit,
        )
        .await?;
        let entries = hydrate_union_entries(&self.pool, matches, viewer_id).await?;

        Ok(SearchResult {
            entries: PaginatedLibraryResult {
                items: entries,
                total: item_total + show_total,
                offset,
                limit,
                next_cursor: None,
            },
            people,
            suggestion: None,
        })
    }
}
