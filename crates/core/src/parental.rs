//! Parental controls — content-rating severity mapping and the per-user
//! restriction used by query-layer enforcement. The types live in
//! `mariner-types` (repository SQL binds them) and are re-exported here.

pub use mariner_types::content_restriction::{
    ContentRestriction, RATING_LEVELS, allowed_ratings, rating_level, validate_max_content_rating,
};
