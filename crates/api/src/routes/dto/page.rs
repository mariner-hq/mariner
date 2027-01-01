use mariner_core::PageInfo;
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
    pub fn from_rows(items: Vec<T>, info: PageInfo) -> Self {
        Self {
            items,
            offset: info.window.offset(),
            limit: info.window.limit(),
            has_more: info.has_more,
        }
    }
}
