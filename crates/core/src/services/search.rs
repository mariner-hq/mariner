//! Search service — local title-substring search (ADR-022).

use crate::models::media_item;
use crate::parental::ContentRestriction;
use crate::services::browse::{enrich_items, PaginatedItemsResult};
use crate::services::ServiceError;
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;

/// Search capability: title substring matching against effective metadata,
/// with the same batch enrichment as browse listings.
#[derive(Clone)]
pub struct SearchService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl SearchService {
    /// Create a search service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    /// Attach the handle. Called from main.rs after AppState construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> &WriteActorHandle {
        self.write_actor
            .as_ref()
            .expect("write_actor not set — call with_write_actor() before any write")
    }

    /// Search media items by title substring, optionally filtered by media
    /// type, paginated and enriched.
    ///
    /// An empty or whitespace-only query returns an empty page (not an error).
    /// `restriction` (MAR-034) excludes restricted items at the query layer.
    pub async fn search(
        &self,
        query: &str,
        media_type: Option<&str>,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        // Empty query returns empty results — not an error.
        if query.trim().is_empty() {
            return Ok(PaginatedItemsResult {
                items: Vec::new(),
                total: 0,
                offset,
                limit,
            });
        }

        // Run count and results queries in parallel.
        let search_params = media_item::SearchByTitle {
            query,
            media_type,
            offset,
            limit,
        };
        let (total, items) = tokio::try_join!(
            media_item::count_search_by_title(&self.pool, query, media_type, restriction),
            media_item::search_by_title(&self.pool, &search_params, restriction),
        )?;

        let items = enrich_items(&self.pool, self.wa(), items).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
        })
    }
}
