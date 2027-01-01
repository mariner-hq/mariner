//! Shared query-parameter and pagination helpers for item-returning routes —
//! one offset/limit contract for collections, favorites, shows, seasons,
//! artists, and albums.

use mariner_core::PageWindow;
use serde::Deserialize;

/// Query parameters for paginated item listing.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PaginationParams {
    /// Number of items to skip (default: 0).
    pub offset: Option<i64>,
    /// Maximum items to return (default: 20, max: 100).
    pub limit: Option<i64>,
}

/// Paging an embedded collection is opt-in on existing v1 detail endpoints.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct EmbeddedPageParams {
    /// Skip this many rows (default 0). Supplying offset alone requests a page of 20.
    pub offset: Option<i64>,
    /// Omit both offset and limit to return all rows. Pages default to 20 rows. Limits are clamped to the range 1 to 100.
    pub limit: Option<i64>,
}

impl EmbeddedPageParams {
    /// Existing detail responses embedded every child. Only an explicit
    /// offset or limit opts into a bounded child list.
    pub(crate) fn embedded_window(self) -> PageWindow {
        if self.offset.is_none() && self.limit.is_none() {
            PageWindow::LEGACY_ALL
        } else {
            PaginationParams {
                offset: self.offset,
                limit: self.limit,
            }
            .into()
        }
    }
}

/// Default number of items per page.
pub(crate) const DEFAULT_PAGE_LIMIT: i64 = PageWindow::DEFAULT_LIMIT;

#[cfg(test)]
pub(crate) const MAX_PAGE_LIMIT: i64 = PageWindow::MAX_LIMIT;

/// Clamp raw pagination params into a valid `(offset, limit)` pair.
pub(crate) fn clamp_pagination(params: PaginationParams) -> (i64, i64) {
    let page = PageWindow::from(params);
    (page.offset(), page.limit())
}

impl From<PaginationParams> for PageWindow {
    fn from(params: PaginationParams) -> Self {
        Self::new(
            params.offset.unwrap_or(0),
            params.limit.unwrap_or(DEFAULT_PAGE_LIMIT),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_page_contract_explains_when_limits_apply() {
        let spec: serde_json::Value =
            serde_json::from_str(&crate::openapi_json().unwrap()).unwrap();
        for path in [
            "/api/v1/artists/{id}",
            "/api/v1/libraries/{id}/markers-status",
        ] {
            let params = spec["paths"][path]["get"]["parameters"].as_array().unwrap();
            let limit = params.iter().find(|p| p["name"] == "limit").unwrap();
            let description = limit["description"].as_str().unwrap();
            for rule in ["all", "offset", "20", "1 to 100"] {
                assert!(description.contains(rule), "{path}: {description}");
            }
        }
    }

    #[test]
    fn page_bounds() {
        for (offset, limit, expected) in [
            (None, None, (0, 20)),
            (Some(-1), Some(0), (0, 1)),
            (Some(7), Some(i64::MAX), (7, 100)),
        ] {
            assert_eq!(
                clamp_pagination(PaginationParams { offset, limit }),
                expected
            );
        }
    }
}
