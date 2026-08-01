//! Shared query-parameter and pagination helpers for item-returning routes.
//!
//! Extracted from `libraries.rs` when collections, favorites, shows, seasons,
//! artists, and albums all needed the same offset/limit contract — importing
//! pagination from `libraries` made the dependency direction wrong.

use serde::Deserialize;

/// Query parameters for paginated item listing.
#[derive(Debug, Deserialize)]
pub struct PaginationParams {
    /// Number of items to skip (default: 0).
    pub offset: Option<i64>,
    /// Maximum items to return (default: 20, max: 100).
    pub limit: Option<i64>,
}

/// Default number of items per page.
pub(crate) const DEFAULT_PAGE_LIMIT: i64 = 20;

/// Maximum number of items per page.
pub(crate) const MAX_PAGE_LIMIT: i64 = 100;

/// Clamp raw pagination params into a valid `(offset, limit)` pair.
pub(crate) fn clamp_pagination(params: PaginationParams) -> (i64, i64) {
    let offset = params.offset.unwrap_or(0).max(0);
    let limit = params
        .limit
        .unwrap_or(DEFAULT_PAGE_LIMIT)
        .clamp(1, MAX_PAGE_LIMIT);
    (offset, limit)
}
