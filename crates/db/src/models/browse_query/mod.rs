//! Browse query model and compiler; the repo functions are re-exported here.

mod collection_members;
mod cursor;
mod filters;
mod keyset;
mod model;
mod related;
mod repo;

pub use collection_members::count_collection_members;
pub use cursor::{BrowseCursor, CursorValue};
pub use model::{
    BrowseQuery, BrowseScope, Conjunction, FilterField, FilterNode, FilterOperator, FilterValue,
    MAX_FILTER_CHILDREN, MAX_FILTER_DEPTH, SortDirection, SortField, SortKey, SortKeys,
    parse_sort_key, parse_sort_keys, serialize_sort_keys, sort_token, validate_clause,
    validate_filter_node,
};
mod related_shows;
pub use related::{
    MovieAccess, MovieSignals, TitleAccess, TitleSignals, related_movies, visible_movie_cards,
};
pub use related_shows::{related_shows, visible_show_cards};

#[cfg(feature = "test-utils")]
pub use repo::*;
#[cfg(not(feature = "test-utils"))]
pub use repo::*;

#[cfg(test)]
mod tests;
