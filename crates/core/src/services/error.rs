//! Errors from the application service layer.
//!
//! Services wrap repository errors without inventing new variants — the
//! repositories already produce typed, domain-meaningful errors (`ModelError`).
//! A dedicated `ServiceError` keeps the service API surface independent of
//! any single repository so the mapping to HTTP responses stays centralized
//! in the API crate.

use mariner_db::models::ModelError;
use mariner_providers::ProviderError;
use thiserror::Error;

/// Errors that can be produced while executing a service use case.
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum ServiceError {
    /// A repository/domain-model error surfaced by the underlying query.
    #[error(transparent)]
    Repository(#[from] ModelError),

    /// A profile persona/avatar validation failure.
    #[error(transparent)]
    Profile(#[from] crate::profile::ProfileError),

    /// A profile-preference registry/validation failure.
    #[error(transparent)]
    Preference(#[from] crate::preferences::PreferenceError),

    /// The server cannot fulfil the request right now (e.g. a full queue or
    /// a disabled capability); distinct from a malformed request.
    #[error("{0}")]
    Unavailable(String),

    /// A provider-level error surfaced by a metadata provider call.
    #[error(transparent)]
    Provider(#[from] ProviderError),

    /// An enrichment pipeline error.
    #[error(transparent)]
    Enrichment(#[from] crate::services::enrichment::EnrichmentError),

    /// An OIDC provider-discovery failure (IdP unreachable or not an OIDC
    /// issuer). Treated as transient at startup — the caller may disable SSO
    /// and continue rather than fail the whole process.
    #[error("OIDC discovery failed: {0}")]
    OidcDiscovery(String),

    /// A library path that is empty or not an existing directory.
    #[error("invalid library path {path:?}: {reason}")]
    LibraryPathInvalid {
        /// The offending path.
        path: String,
        /// Why the path was rejected (required / does not exist / not a directory).
        reason: String,
    },

    /// A library path change rejected by the path-lock rule: a path may only
    /// change while the library is empty or its path is unset.
    #[error(
        "library path is locked — it contains {item_count} item(s); moving a library is planned work"
    )]
    LibraryPathLocked {
        /// Number of items currently in the library.
        item_count: i64,
    },

    /// The single-writer `WriteActor` handle was not attached before a write
    /// was attempted. Indicates a wiring bug — every service that writes must
    /// call `with_write_actor` during construction.
    #[error("write actor is not configured")]
    WriteActorNotConfigured,

    /// The item service was not attached before an operation that needs it
    /// (e.g. collecting cache paths before a duplicate removal). Indicates a
    /// wiring bug.
    #[error("item service is not configured")]
    ItemServiceNotConfigured,

    /// The on-demand queue was not attached before a background generation
    /// pass was requested. Indicates a wiring gap — the binary attaches it via
    /// `TrickplayService::with_queue`.
    #[error("trickplay job queue is not configured")]
    TrickplayPoolNotConfigured,

    /// A caller-supplied value failed a service-level validation. Maps to 422.
    #[error("{0}")]
    InvalidInput(String),
}

impl From<crate::services::ops::jobs::QueueError> for ServiceError {
    /// Queue admission failures are transient server-side conditions: a full
    /// queue is 503, never a malformed request.
    fn from(error: crate::services::ops::jobs::QueueError) -> Self {
        ServiceError::Unavailable(error.to_string())
    }
}

impl From<crate::services::mount_health::MountError> for ServiceError {
    /// An offline library mount is a transient server-side condition — the
    /// cached circuit state, never a fresh syscall — so it maps to 503.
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
