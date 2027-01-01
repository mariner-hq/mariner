use mariner_core::PageWindow;
use serde::Serialize;
use utoipa::ToSchema;

/// A bounded operational listing. No global count is needed for next/previous.
#[derive(Debug, Serialize, ToSchema)]
pub struct PageResponse<T> {
    pub items: Vec<T>,
    pub offset: i64,
    pub limit: i64,
    pub has_more: bool,
}

impl<T> PageResponse<T> {
    pub fn from_rows(mut items: Vec<T>, window: PageWindow) -> Self {
        let limit = if window.limit() == i64::MAX {
            items.len() as i64
        } else {
            window.limit()
        };
        let has_more = items.len() > limit as usize;
        items.truncate(limit as usize);
        Self {
            items,
            offset: window.offset(),
            limit,
            has_more,
        }
    }
}
