/// An offset window for operational lists. The extra row is private to the
/// repository/service boundary and avoids a second count query.
#[derive(Clone, Copy, Debug)]
pub struct PageWindow {
    offset: i64,
    limit: i64,
}

impl PageWindow {
    pub const DEFAULT_LIMIT: i64 = 20;
    pub const MAX_LIMIT: i64 = 100;

    pub fn new(offset: i64, limit: i64) -> Self {
        Self {
            offset: offset.max(0),
            limit: limit.clamp(1, Self::MAX_LIMIT),
        }
    }

    pub fn offset(self) -> i64 {
        self.offset
    }

    pub fn limit(self) -> i64 {
        self.limit
    }

    pub fn fetch_limit(self) -> i64 {
        self.limit + 1
    }
}

impl Default for PageWindow {
    fn default() -> Self {
        Self::new(0, Self::DEFAULT_LIMIT)
    }
}
