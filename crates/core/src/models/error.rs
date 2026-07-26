use thiserror::Error;

/// Errors that can occur when working with domain models.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// A library with the given identifier was not found.
    #[error("library not found: {0}")]
    LibraryNotFound(String),

    /// A media item with the given identifier was not found.
    #[error("media item not found: {0}")]
    MediaItemNotFound(String),

    /// A media metadata record with the given identifier was not found.
    #[error("media metadata not found: {0}")]
    MediaMetadataNotFound(String),

    /// A metadata override with the given identifier was not found.
    #[error("metadata override not found: {0}")]
    MetadataOverrideNotFound(String),

    /// A user with the given identifier was not found.
    #[error("user not found: {0}")]
    UserNotFound(String),

    /// The provided library type string is invalid.
    #[error("invalid library type: {0}")]
    InvalidLibraryType(String),

    /// A database-level error (constraint violation, connection issue, etc.).
    #[error("database error: {0}")]
    DatabaseError(String),
}
