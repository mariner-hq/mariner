//! Theme validation, resolution, and persistence errors.

use mariner_db::models::ModelError;
use thiserror::Error;

/// Theme loading/resolution failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ThemeError {
    #[error("unsupported theme schema {found} (expected {expected})")]
    UnsupportedSchema { found: u32, expected: u32 },
    #[error("invalid theme manifest: {0}")]
    Invalid(String),
    #[error("unknown theme: {0}")]
    Unknown(String),
    #[error("theme `{0}` is part of an `extends` cycle")]
    Cycle(String),
    #[error("theme `{child}` extends unknown theme `{parent}`")]
    UnknownParent { child: String, parent: String },
    #[error("theme writes are unavailable")]
    Unavailable,
    #[error(transparent)]
    Repository(#[from] ModelError),
    #[error("built-in theme `{0}` cannot be modified")]
    Builtin(String),
    #[error("active theme `{0}` cannot be deleted")]
    Active(String),
    #[error("theme `{0}` is extended by another uploaded package")]
    InUse(String),
}
