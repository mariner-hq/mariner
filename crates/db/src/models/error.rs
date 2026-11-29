use thiserror::Error;

/// Errors that can occur when working with domain models.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModelError {
    /// A library with the given identifier was not found.
    #[error("library not found: {0}")]
    LibraryNotFound(String),

    /// A library with the given name already exists (unique constraint on
    /// `libraries.name`). Carries the offending name for the 409 message.
    #[error("a library named '{0}' already exists")]
    DuplicateLibrary(String),

    /// A media item with the given identifier was not found.
    #[error("media item not found: {0}")]
    MediaItemNotFound(String),

    /// A media metadata record with the given identifier was not found.
    #[error("media metadata not found: {0}")]
    MediaMetadataNotFound(String),

    /// A metadata override with the given identifier was not found.
    #[error("metadata override not found: {0}")]
    MetadataOverrideNotFound(String),

    /// A collection with the given identifier was not found.
    #[error("collection not found: {0}")]
    CollectionNotFound(String),

    /// A TV show with the given identifier was not found.
    #[error("TV show not found: {0}")]
    TvShowNotFound(String),

    /// A TV season with the given identifier was not found.
    #[error("TV season not found: {0}")]
    TvSeasonNotFound(String),

    /// An artist with the given identifier was not found.
    #[error("artist not found: {0}")]
    ArtistNotFound(String),

    /// An album with the given identifier was not found.
    #[error("album not found: {0}")]
    AlbumNotFound(String),

    /// A genre with the given identifier was not found.
    #[error("genre not found: {0}")]
    GenreNotFound(String),

    /// A company with the given identifier was not found.
    #[error("company not found: {0}")]
    CompanyNotFound(String),

    /// A person with the given identifier was not found.
    #[error("person not found: {0}")]
    PersonNotFound(String),

    /// A user with the given identifier was not found.
    #[error("user not found: {0}")]
    UserNotFound(String),

    /// A profile with the given identifier was not found.
    #[error("profile not found: {0}")]
    ProfileNotFound(String),

    /// An account already has a profile (unique constraint on `profiles.user_id`).
    #[error("a profile already exists for user: {0}")]
    DuplicateProfile(String),

    /// A user with the given username already exists (unique constraint on
    /// `users.username`). Carries the offending name for the 409 message.
    #[error("a user named '{0}' already exists")]
    DuplicateUser(String),

    /// The operation would leave the server with no admin account — demoting
    /// or deleting the last remaining admin is refused (409).
    #[error("{0}")]
    LastAdminLocked(String),

    /// A user favorite (watchlist) entry for the given (user, item) pair was not found.
    #[error("user favorite not found: {0}")]
    UserFavoriteNotFound(String),

    /// A smart playlist with the given identifier was not found.
    #[error("smart playlist not found: {0}")]
    SmartPlaylistNotFound(String),

    /// A playback resume state for the given (user, item) pair was not found.
    #[error("playback state not found: {0}")]
    PlaybackStateNotFound(String),

    /// A subtitle track with the given identifier was not found.
    #[error("subtitle track not found: {0}")]
    SubtitleNotFound(String),

    /// Trickplay thumbnail data for the given media item has not been generated.
    #[error("trickplay data not found for item: {0}")]
    TrickplayNotFound(String),

    /// A download record with the given identifier was not found.
    #[error("download not found: {0}")]
    DownloadNotFound(String),

    /// A webhook configuration with the given identifier was not found.
    #[error("webhook config not found: {0}")]
    WebhookConfigNotFound(String),

    /// A database backup with the given identifier was not found.
    #[error("backup not found: {0}")]
    BackupNotFound(String),

    /// A scan schedule for the given library was not found.
    #[error("scan schedule not found: {0}")]
    ScanScheduleNotFound(String),

    /// An authentication session with the given token was not found.
    #[error("session not found: {0}")]
    SessionNotFound(String),

    /// A client device with the given identifier was not found (or is not
    /// visible to the caller — same 404, no existence leak).
    #[error("device not found: {0}")]
    DeviceNotFound(String),

    /// A scheduled task with the given identifier was not found.
    #[error("scheduled task not found: {0}")]
    ScheduledTaskNotFound(String),

    /// An on-demand job with the given identifier was not found.
    #[error("job not found: {0}")]
    JobNotFound(String),

    /// The provided string is not a valid UUID identifier.
    ///
    /// The stored value is truncated to 100 characters to bound error
    /// message sizes from path parameters or request bodies.
    #[error("not a valid UUID identifier: {0}")]
    InvalidId(String),

    /// The provided library type string is invalid.
    #[error("invalid library type: {0}")]
    InvalidLibraryType(String),

    /// The provided subtitle source string is invalid (expected embedded or external).
    #[error("invalid subtitle source: {0}")]
    InvalidSubtitleSource(String),

    /// The provided field name is not a valid override field.
    #[error(
        "invalid override field name: {0} (valid: title, year, overview, runtime, poster_url)"
    )]
    InvalidFieldName(String),

    /// The provided override value is invalid for the given field.
    /// E.g. a non-numeric string passed for `year` or `runtime`.
    #[error("{field_name}: {message}")]
    InvalidFieldValue {
        /// The field that was being overridden.
        field_name: String,
        /// Human-readable explanation of why the value was rejected.
        message: String,
    },

    /// A database-level error (constraint violation, connection issue, etc.).
    #[error("database error: {0}")]
    DatabaseError(String),

    /// An attempt to construct a model value that violates a domain invariant
    /// (via its constructor or builder).
    #[error("invalid model: {0}")]
    InvalidModel(&'static str),

    /// The provided username or password does not match any known account.
    /// Deliberately does not distinguish between "no such user" and "wrong
    /// password" — leaking that difference enables username enumeration.
    #[error("invalid username or password")]
    InvalidCredentials,

    /// Registration of the first admin account is closed because at least one
    /// user already exists (first-run-only open registration).
    #[error("registration is closed — an admin account already exists")]
    RegistrationClosed,

    /// The authenticated user does not have the required role for this
    /// operation (admin-only endpoints).
    #[error("insufficient permissions")]
    InsufficientPermissions,

    /// The supplied PIN does not match the account's stored PIN hash
    /// (the session PIN used to temporarily lift a content restriction).
    #[error("incorrect PIN")]
    InvalidPin,

    /// The PIN override is temporarily locked after too many failed attempts.
    /// Carries the number of seconds the client should wait before retrying.
    #[error("too many incorrect PIN attempts; try again in {retry_after_seconds} seconds")]
    PinLocked { retry_after_seconds: i64 },

    /// A guest share token that does not exist.
    #[error("share token not found: {0}")]
    ShareTokenNotFound(String),

    /// A guest share token whose expiry timestamp is in the past.
    #[error("share token has expired: {0}")]
    ShareTokenExpired(String),

    /// A guest share token that was revoked by an admin — rejected
    /// even though its natural expiry may still be in the future.
    #[error("share token has been revoked: {0}")]
    ShareTokenRevoked(String),

    /// A valid guest share token was used outside its scope — e.g.
    /// an item-scoped token used to browse the containing library, or a
    /// library-scoped token used to read an item from a different library.
    #[error("share token does not cover this scope")]
    ShareTokenScopeMismatch,
}

impl From<mariner_types::TypeError> for ModelError {
    fn from(err: mariner_types::TypeError) -> Self {
        match err {
            mariner_types::TypeError::InvalidId(value) => ModelError::InvalidId(value),
            mariner_types::TypeError::InvalidLibraryType(value) => {
                ModelError::InvalidLibraryType(value)
            }
            // `TypeError` is `#[non_exhaustive]`; a future shared type error has
            // no dedicated model variant, so surface it as a generic invalid
            // model rather than refusing to compile.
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
