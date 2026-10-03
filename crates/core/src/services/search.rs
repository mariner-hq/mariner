//! Search service — local title/person-name search.

use crate::services::browse::{hydrate_union_entries, PaginatedLibraryResult};
use crate::services::person::PersonWithCount;
use crate::services::{ServiceError, Viewer};
use mariner_db::models::{media_item, person, tv_show, ModelError};
use sqlx::SqlitePool;

/// People-search cap — the search page shows a fixed-size people section.
const PEOPLE_SEARCH_CAP: i64 = 20;

/// Search results: structured library entries (movies/music/tv-with-seasons)
/// plus a capped list of people whose names matched the query.
#[derive(Debug, Clone)]
pub struct SearchResult {
    pub entries: PaginatedLibraryResult,
    pub people: Vec<PersonWithCount>,
}

/// Search capability: title/person-name substring matching, with the same
/// batch enrichment as browse listings.
#[derive(Clone)]
pub struct SearchService {
    pool: SqlitePool,
}

impl SearchService {
    /// Create a search service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Search media items and TV shows by title or cast/crew name substring,
    /// optionally filtered by media type, paginated and enriched — plus a
    /// capped list of people whose names match the query.
    ///
    /// Episodes are never returned: a TV hit surfaces as its show. An empty or
    /// whitespace-only query returns an empty result (not an error).
    /// `restriction` excludes restricted items at the query layer.
    /// `allowed` restricts to the viewer's granted libraries (MAR-033) —
    /// `None` (admins) is unrestricted.
    //
    // 8 params — ADR-020 acknowledges the ergonomics wart; bundling viewer
    // + is_admin + allowed into a context object is the documented follow-up
    // if the signature grows again.
    #[allow(clippy::too_many_arguments)]
    pub async fn search(
        &self,
        query: &str,
        media_type: Option<&str>,
        offset: i64,
        limit: i64,
        viewer: &Viewer,
    ) -> Result<SearchResult, ServiceError> {
        let restriction = viewer.restriction();
        let allowed = viewer.allowed_libraries();
        let viewer = viewer.user_id.clone();
        if query.trim().is_empty() {
            return Ok(SearchResult {
                entries: PaginatedLibraryResult {
                    items: Vec::new(),
                    total: 0,
                    offset,
                    limit,
                },
                people: Vec::new(),
            });
        }

        let search_shows = media_type.is_none() || media_type == Some("tv");

        let (item_total, show_total, people) = tokio::try_join!(
            media_item::count_search_by_title(&self.pool, query, media_type, restriction, allowed),
            async {
                if search_shows {
                    Ok::<_, ModelError>(
                        tv_show::count_search_shows(&self.pool, query, restriction, allowed)
                            .await?,
                    )
                } else {
                    Ok(0)
                }
            },
            async {
                // People are scoped like the media results: a name with no
                // credit the viewer may see is omitted, and the count is the
                // same distinct-title number the credits listing reports.
                let people = person::search_by_name_like(
                    &self.pool,
                    query,
                    PEOPLE_SEARCH_CAP,
                    restriction,
                    allowed,
                )
                .await?;
                Ok::<_, ModelError>(
                    people
                        .into_iter()
                        .map(|(person, credit_count)| PersonWithCount {
                            person,
                            credit_count,
                        })
                        .collect(),
                )
            },
        )?;

        // The union orders items + shows by title and applies the page window.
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
        let entries = hydrate_union_entries(&self.pool, matches, viewer).await?;

        Ok(SearchResult {
            entries: PaginatedLibraryResult {
                items: entries,
                total: item_total + show_total,
                offset,
                limit,
            },
            people,
        })
    }
}
