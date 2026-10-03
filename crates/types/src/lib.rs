//! Plain shared data for the Mariner workspace: entity identifiers, shared
//! enums, the content-rating vocabulary, and persisted/interchange structs.
//!
//! No I/O and no logic beyond constructors that enforce an invariant. The
//! `sqlx` feature adds the SQLite conversions the database crate needs; it is
//! off everywhere else.

use thiserror::Error;

pub mod content_restriction;
mod domain;
mod enums;
mod normalize;

pub use content_restriction::ContentRestriction;
pub use domain::*;
pub use enums::{
    DetectionMethod, LibraryType, MarkerKind, MarkerSource, ProfileError, ProfileKind,
};
pub use normalize::normalize_name;

/// Errors raised while parsing or validating shared data types.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TypeError {
    /// The provided string is not a valid UUID identifier.
    ///
    /// The stored value is truncated to 100 characters to bound error
    /// message sizes from path parameters or request bodies.
    #[error("not a valid UUID identifier: {0}")]
    InvalidId(String),

    /// The provided library type string is invalid.
    #[error("invalid library type: {0}")]
    InvalidLibraryType(String),
}
