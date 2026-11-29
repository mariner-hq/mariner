//! Browse query model and compiler.
//!
//! External modules import only the types re-exported here; the compiler's
//! repository functions are crate-internal (see the cfg'd re-exports below).

mod collection_members;
mod cursor;
mod filters;
mod keyset;
mod model;
mod repo;

pub use collection_members::count_collection_members;
pub use cursor::{BrowseCursor, CursorValue};
pub use model::{
    parse_sort_key, parse_sort_keys, serialize_sort_keys, sort_token, validate_clause,
    validate_filter_node, BrowseQuery, BrowseScope, Conjunction, FilterField, FilterNode,
    FilterOperator, FilterValue, SortDirection, SortField, SortKey, SortKeys, MAX_FILTER_CHILDREN,
    MAX_FILTER_DEPTH,
};

// Compiler functions are crate-internal: re-exported `pub` in production
// builds and `pub` under the `test-utils` feature for cross-crate tests.
#[cfg(feature = "test-utils")]
pub use repo::*;
#[cfg(not(feature = "test-utils"))]
pub use repo::*;

#[cfg(test)]
mod tests;
