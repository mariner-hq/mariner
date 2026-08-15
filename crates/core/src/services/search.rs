//! Search service — local title/person-name search.

use crate::domain::{ItemId, PersonId, ShowId, UserId};
use crate::models::{media_item, person, tv_show, ModelError};
use crate::parental::ContentRestriction;
use crate::services::browse::{enrich_items, EnrichedItem, PaginatedItemsResult};
use crate::services::person::PersonWithCount;
use crate::services::show::ShowWithCount;
use crate::services::ServiceError;
use sqlx::SqlitePool;
use std::collections::HashMap;

/// People-search cap — the search page shows a fixed-size people section.
const PEOPLE_SEARCH_CAP: i64 = 20;

/// Search results: paginated items + shows (episodes collapse into their show)
/// plus a capped list of people whose names matched the query.
pub struct SearchResult {
    pub items: PaginatedItemsResult,
    pub shows: Vec<ShowWithCount>,
    /// Total number of matching shows (combined pagination metadata).
    pub shows_total: i64,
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
    pub async fn search(
        &self,
        query: &str,
        media_type: Option<&str>,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
    ) -> Result<SearchResult, ServiceError> {
        if query.trim().is_empty() {
            return Ok(SearchResult {
                items: PaginatedItemsResult {
                    items: Vec::new(),
                    total: 0,
                    offset,
                    limit,
                },
                shows: Vec::new(),
                shows_total: 0,
                people: Vec::new(),
            });
        }

        let search_shows = media_type.is_none() || media_type == Some("tv");

        let (item_total, show_total, people) = tokio::try_join!(
            media_item::count_search_by_title(&self.pool, query, media_type, restriction),
            async {
                if search_shows {
                    Ok::<_, ModelError>(
                        tv_show::count_search_shows(&self.pool, query, restriction).await?,
                    )
                } else {
                    Ok(0)
                }
            },
            async {
                let people =
                    person::search_by_name_like(&self.pool, query, PEOPLE_SEARCH_CAP).await?;
                let ids: Vec<PersonId> = people.iter().map(|p| p.id.clone()).collect();
                // Credit counts are deliberately unrestricted: they match
                // `GET /people` and `GET /people/{id}`, which also report
                // total credits for every user. Only the credits *listing*
                // (`/people/{id}/credits`) enforces the restriction — a count
                // is metadata, not content.
                let counts = person::count_credits_by_people_batch(&self.pool, &ids).await?;
                Ok::<_, ModelError>(
                    people
                        .into_iter()
                        .map(|person| PersonWithCount {
                            credit_count: counts.get(&person.id).copied().unwrap_or(0),
                            person,
                        })
                        .collect(),
                )
            },
        )?;

        // The union orders items + shows by title and applies the page window.
        let matches =
            media_item::search_matches(&self.pool, query, media_type, restriction, offset, limit)
                .await?;
        let mut item_ids: Vec<ItemId> = Vec::new();
        let mut show_ids: Vec<ShowId> = Vec::new();
        for m in &matches {
            match m.result_kind.as_str() {
                "item" => item_ids.push(ItemId::parse_str(&m.result_id)?),
                "show" => show_ids.push(ShowId::parse_str(&m.result_id)?),
                other => {
                    return Err(ServiceError::Repository(ModelError::DatabaseError(
                        format!("search returned unknown result kind: {other}"),
                    )));
                }
            }
        }

        let (items, shows, show_counts) = tokio::try_join!(
            async {
                let raw = media_item::find_by_ids(&self.pool, &item_ids).await?;
                enrich_items(&self.pool, raw, viewer).await
            },
            async { Ok::<_, ServiceError>(tv_show::find_by_ids(&self.pool, &show_ids).await?) },
            async {
                Ok::<_, ServiceError>(media_item::counts_by_show_ids(&self.pool, &show_ids).await?)
            },
        )?;

        // Rebuild both lists in the union's order.
        let mut item_map: HashMap<String, EnrichedItem> = items
            .into_iter()
            .map(|item| (item.item.id.to_string(), item))
            .collect();
        let mut show_map: HashMap<String, tv_show::TvShow> = shows
            .into_iter()
            .map(|show| (show.id.to_string(), show))
            .collect();

        let mut ordered_items = Vec::with_capacity(item_ids.len());
        let mut ordered_shows = Vec::with_capacity(show_ids.len());
        for m in &matches {
            match m.result_kind.as_str() {
                "item" => {
                    if let Some(item) = item_map.remove(m.result_id.as_str()) {
                        ordered_items.push(item);
                    }
                }
                "show" => {
                    if let Some(show) = show_map.remove(m.result_id.as_str()) {
                        ordered_shows.push(ShowWithCount {
                            episode_count: show_counts.get(&show.id).copied().unwrap_or(0),
                            show,
                        });
                    }
                }
                _ => {}
            }
        }

        Ok(SearchResult {
            items: PaginatedItemsResult {
                items: ordered_items,
                total: item_total,
                offset,
                limit,
            },
            shows: ordered_shows,
            shows_total: show_total,
            people,
        })
    }
}
