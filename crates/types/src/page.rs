/// An offset window for operational lists. The extra row is private to the
/// repository/service boundary and avoids a second count query.
#[derive(Clone, Copy, Debug)]
pub struct PageWindow {
    offset: i64,
    limit: i64,
}

/// Continuation survives enrichment and mapping without exposing the extra row.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct PageInfo {
    pub window: PageWindow,
    pub has_more: bool,
}

#[derive(Debug)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub info: PageInfo,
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

    /// Call immediately after fetching the visible rows, before enrichment.
    pub fn finish<T>(self, mut items: Vec<T>) -> Page<T> {
        let has_more = items.len() > self.limit as usize;
        items.truncate(self.limit as usize);
        Page {
            items,
            info: PageInfo {
                window: self,
                has_more,
            },
        }
    }
}

impl Default for PageWindow {
    fn default() -> Self {
        Self::new(0, Self::DEFAULT_LIMIT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_visible_successor_sets_continuation() {
        let window = PageWindow::new(4, 2);
        for (rows, expected, more) in [
            (vec![], vec![], false),
            (vec![5, 6], vec![5, 6], false),
            (vec![5, 6, 7], vec![5, 6], true),
        ] {
            let page = window.finish(rows);
            assert_eq!(page.info.window.offset(), 4);
            assert_eq!(page.info.window.limit(), 2);
            assert_eq!(page.info.has_more, more);
            assert_eq!(page.items, expected);
        }
    }
}
