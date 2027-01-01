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
        let has_more = items.len() > window.limit() as usize;
        items.truncate(window.limit() as usize);
        Self {
            items,
            offset: window.offset(),
            limit: window.limit(),
            has_more,
        }
    }
}
