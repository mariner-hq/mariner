//! Parental controls — content-rating severity mapping and the per-user
//! restriction used by query-layer enforcement.
//!
//! The rating vocabulary and [`ContentRestriction`] live in `mariner-types`
//! because repository SQL binds them directly; this module re-exports them
//! for the workspace.

pub use mariner_types::content_restriction::{
    allowed_ratings, max_rating_level, rating_level, validate_max_content_rating,
    ContentRestriction, RATING_LEVELS,
};
