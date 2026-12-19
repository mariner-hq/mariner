use thiserror::Error;

/// Errors that can occur when working with domain models.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModelError {
    #[error("library not found: {0}")]
    LibraryNotFound(String),

    /// Unique constraint on `libraries.name`; carries the name for the 409 body.
    #[error("a library named '{0}' already exists")]
    DuplicateLibrary(String),

    #[error("media item not found: {0}")]
    MediaItemNotFound(String),

    #[error("media metadata not found: {0}")]
    MediaMetadataNotFound(String),

    #[error("metadata override not found: {0}")]
    MetadataOverrideNotFound(String),

    #[error("collection not found: {0}")]
    CollectionNotFound(String),

    #[error("TV show not found: {0}")]
    TvShowNotFound(String),

    #[error("TV season not found: {0}")]
    TvSeasonNotFound(String),

    #[error("artist not found: {0}")]
    ArtistNotFound(String),

    #[error("album not found: {0}")]
    AlbumNotFound(String),

    #[error("genre not found: {0}")]
    GenreNotFound(String),

    #[error("company not found: {0}")]
    CompanyNotFound(String),

    #[error("person not found: {0}")]
    PersonNotFound(String),

    #[error("user not found: {0}")]
    UserNotFound(String),

    #[error("profile not found: {0}")]
    ProfileNotFound(String),

    /// Unique constraint on `profiles.user_id`.
    #[error("a profile already exists for user: {0}")]
    DuplicateProfile(String),

    /// Unique constraint on `users.username`; carries the name for the 409 body.
    #[error("a user named '{0}' already exists")]
    DuplicateUser(String),

    /// Refused rather than leaving the server with no admin account (409).
    #[error("{0}")]
    LastAdminLocked(String),

    #[error("user favorite not found: {0}")]
    UserFavoriteNotFound(String),

    #[error("smart playlist not found: {0}")]
    SmartPlaylistNotFound(String),

    #[error("playback state not found: {0}")]
    PlaybackStateNotFound(String),

    #[error("subtitle track not found: {0}")]
    SubtitleNotFound(String),

    #[error("trickplay data not found for item: {0}")]
    TrickplayNotFound(String),

    #[error("download not found: {0}")]
    DownloadNotFound(String),

    #[error("webhook config not found: {0}")]
    WebhookConfigNotFound(String),

    #[error("backup not found: {0}")]
    BackupNotFound(String),

    #[error("scan schedule not found: {0}")]
    ScanScheduleNotFound(String),

    #[error("session not found: {0}")]
    SessionNotFound(String),

    /// Also returned when the device is simply not visible to the caller — same
    /// 404, so existence never leaks.
    #[error("device not found: {0}")]
    DeviceNotFound(String),

    #[error("scheduled task not found: {0}")]
    ScheduledTaskNotFound(String),

    #[error("job not found: {0}")]
    JobNotFound(String),

    /// The stored value is truncated to 100 characters to bound error message
    /// sizes from path parameters or request bodies.
    #[error("not a valid UUID identifier: {0}")]
    InvalidId(String),

    #[error("invalid library type: {0}")]
    InvalidLibraryType(String),

    #[error("invalid subtitle source: {0}")]
    InvalidSubtitleSource(String),

    #[error("invalid override field name: {0} (valid: title, year, overview, runtime, poster_url)")]
    InvalidFieldName(String),

    /// E.g. a non-numeric string passed for `year` or `runtime`.
    #[error("{field_name}: {message}")]
    InvalidFieldValue {
        /// The field that was being overridden.
        field_name: String,
        /// Human-readable, already user-facing.
        message: String,
    },

    #[error("database error: {0}")]
    DatabaseError(String),

    /// The single-writer actor is stopped or timed out; map to a retryable
    /// service-unavailable response instead of an internal 500.
    #[error("{0}")]
    WriteUnavailable(String),

    /// A model value that violates a domain invariant (via its constructor or
    /// builder).
    #[error("invalid model: {0}")]
    InvalidModel(&'static str),

    /// Deliberately does not distinguish "no such user" from "wrong password" —
    /// leaking that difference enables username enumeration.
    #[error("invalid username or password")]
    InvalidCredentials,

    /// Open registration is first-run only: it closes once any user exists.
    #[error("registration is closed — an admin account already exists")]
    RegistrationClosed,

    #[error("insufficient permissions")]
    InsufficientPermissions,

    #[error("incorrect PIN")]
    InvalidPin,

    /// Carries the number of seconds the client should wait before retrying.
    #[error("too many incorrect PIN attempts; try again in {retry_after_seconds} seconds")]
    PinLocked { retry_after_seconds: i64 },

    #[error("share token not found: {0}")]
    ShareTokenNotFound(String),

    #[error("share token has expired: {0}")]
    ShareTokenExpired(String),

    /// Rejected even though the token's natural expiry may still be in the future.
    #[error("share token has been revoked: {0}")]
    ShareTokenRevoked(String),

    /// A valid token used outside its scope — an item-scoped token browsing the
    /// containing library, or a library-scoped token reading another library's item.
    #[error("share token does not cover this scope")]
    ShareTokenScopeMismatch,
}

impl From<sqlx::Error> for ModelError {
    fn from(err: sqlx::Error) -> Self {
        ModelError::DatabaseError(err.to_string())
    }
}

impl From<mariner_types::TypeError> for ModelError {
    fn from(err: mariner_types::TypeError) -> Self {
        match err {
            mariner_types::TypeError::InvalidId(value) => ModelError::InvalidId(value),
            mariner_types::TypeError::InvalidLibraryType(value) => {
                ModelError::InvalidLibraryType(value)
            }
            // `TypeError` is `#[non_exhaustive]`, so a future shared type error has
            // no dedicated variant here; surface it as a generic invalid model
            // rather than refusing to compile.
            _ => ModelError::InvalidModel("unexpected shared type error"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_is_stable_for_user_facing_variants() {
        assert_eq!(
            ModelError::LibraryNotFound("movies".into()).to_string(),
            "library not found: movies"
        );
        assert_eq!(
            ModelError::DuplicateLibrary("Movies".into()).to_string(),
            "a library named 'Movies' already exists"
        );
        assert_eq!(
            ModelError::InvalidFieldValue {
                field_name: "year".into(),
                message: "not a number".into(),
            }
            .to_string(),
            "year: not a number"
        );
        assert_eq!(
            ModelError::ShareTokenExpired("token".into()).to_string(),
            "share token has expired: token"
        );
        assert_eq!(
            ModelError::PinLocked {
                retry_after_seconds: 30,
            }
            .to_string(),
            "too many incorrect PIN attempts; try again in 30 seconds"
        );
    }
}
