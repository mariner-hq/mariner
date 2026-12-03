//! Errors from the application service layer.
//! Services wrap typed repository errors instead of inventing variants, so the
//! mapping to HTTP responses stays centralized in the API crate.

use mariner_db::models::ModelError;
use mariner_providers::ProviderError;
use thiserror::Error;

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum ServiceError {
    #[error(transparent)]
    Repository(#[from] ModelError),

    #[error(transparent)]
    Profile(#[from] crate::profile::ProfileError),

    #[error(transparent)]
    Preference(#[from] crate::preferences::PreferenceError),

    /// Server cannot fulfil the request right now (a full queue, a disabled
    /// capability) — distinct from a malformed request.
    #[error("{0}")]
    Unavailable(String),

    #[error(transparent)]
    Provider(#[from] ProviderError),

    #[error(transparent)]
    Enrichment(#[from] crate::services::enrichment::EnrichmentError),

    /// Treated as transient at startup, so the caller may disable SSO and
    /// continue rather than fail the whole process.
    #[error("OIDC discovery failed: {0}")]
    OidcDiscovery(String),

    #[error("invalid library path {path:?}: {reason}")]
    LibraryPathInvalid {
        path: String,
        /// Which check failed (required / does not exist / not a directory).
        reason: String,
    },

    #[error(
        "library path is locked — it contains {item_count} item(s); moving a library is planned work"
    )]
    LibraryPathLocked {
        /// Number of items currently in the library.
        item_count: i64,
    },

    /// Indicates a wiring bug — every service that writes must call
    /// `with_write_actor` during construction.
    #[error("write actor is not configured")]
    WriteActorNotConfigured,

    #[error("item service is not configured")]
    ItemServiceNotConfigured,

    /// Indicates a wiring gap: the binary attaches it via
    /// `TrickplayService::with_queue`.
    #[error("trickplay job queue is not configured")]
    TrickplayPoolNotConfigured,

    /// Maps to 422.
    #[error("{0}")]
    InvalidInput(String),
}

impl From<crate::services::ops::jobs::QueueError> for ServiceError {
    /// A full queue is transient server-side state: 503, never a malformed
    /// request.
    fn from(error: crate::services::ops::jobs::QueueError) -> Self {
        ServiceError::Unavailable(error.to_string())
    }
}

impl From<crate::services::mount_health::MountError> for ServiceError {
    /// An offline mount is transient — read from cached circuit state, never a
    /// fresh syscall — so it maps to 503.
    fn from(error: crate::services::mount_health::MountError) -> Self {
        ServiceError::Unavailable(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_error_display_is_stable() {
        assert_eq!(ServiceError::Unavailable("busy".into()).to_string(), "busy");
        assert_eq!(
            ServiceError::OidcDiscovery("idp down".into()).to_string(),
            "OIDC discovery failed: idp down"
        );
        assert_eq!(
            ServiceError::LibraryPathInvalid {
                path: "/media".into(),
                reason: "does not exist".into(),
            }
            .to_string(),
            "invalid library path \"/media\": does not exist"
        );
        assert_eq!(
            ServiceError::WriteActorNotConfigured.to_string(),
            "write actor is not configured"
        );
        // Transparent variants keep the wrapped error's message.
        assert_eq!(
            ServiceError::Repository(ModelError::LibraryNotFound("movies".into())).to_string(),
            "library not found: movies"
        );
    }
}
