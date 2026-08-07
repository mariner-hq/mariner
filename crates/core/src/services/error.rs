//! Errors from the application service layer.
//!
//! Services wrap repository errors without inventing new variants — the
//! repositories already produce typed, domain-meaningful errors (`ModelError`).
//! A dedicated `ServiceError` keeps the service API surface independent of
//! any single repository so the mapping to HTTP responses stays centralized
//! in the API crate.

use crate::metadata::ProviderError;
use crate::models::ModelError;
use thiserror::Error;

/// Errors that can be produced while executing a service use case.
#[derive(Error, Debug)]
pub enum ServiceError {
    /// A repository/domain-model error surfaced by the underlying query.
    #[error(transparent)]
    Repository(#[from] ModelError),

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
}
