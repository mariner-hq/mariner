//! Live credential checks for keyed metadata providers.
//!
//! Validation constructs a transient provider against the provider's fixed
//! base URL. Callers inject a [`ProviderCredentialValidator`] into the settings
//! service so the HTTP boundary and the persistence path share one decision.
//! The key is never logged or echoed by this module.

use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Mutex;

use crate::{ProviderError, ProviderPacerRegistry, TmdbProvider, TvdbProvider};

/// A provider whose credential can be checked against its live API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderCredential {
    Tmdb,
    Tvdb,
}

impl ProviderCredential {
    /// Every keyed provider that supports live credential validation.
    pub const ALL: [Self; 2] = [Self::Tmdb, Self::Tvdb];

    /// Parse the API/provider identifier (`tmdb`, `tvdb`).
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "tmdb" => Some(Self::Tmdb),
            "tvdb" => Some(Self::Tvdb),
            _ => None,
        }
    }

    /// The provider name used in errors and logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tmdb => "tmdb",
            Self::Tvdb => "tvdb",
        }
    }

    /// The editable setting key holding this provider's secret credential.
    pub fn setting_key(self) -> &'static str {
        match self {
            Self::Tmdb => "providers.tmdb.key",
            Self::Tvdb => "providers.tvdb.key",
        }
    }

    /// The editable setting key holding this provider's enable toggle.
    pub fn enabled_setting_key(self) -> &'static str {
        match self {
            Self::Tmdb => "providers.tmdb.enabled",
            Self::Tvdb => "providers.tvdb.enabled",
        }
    }

    /// Map an editable setting key back to its provider.
    pub fn from_setting_key(key: &str) -> Option<Self> {
        match key {
            "providers.tmdb.key" => Some(Self::Tmdb),
            "providers.tvdb.key" => Some(Self::Tvdb),
            _ => None,
        }
    }
}

/// Tri-state outcome of a live credential check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialCheck {
    /// The provider accepted the credential.
    Valid,
    /// The provider definitively rejected the credential.
    Invalid { detail: String },
    /// The provider could not be asked (transport, timeout, 5xx, rate limit);
    /// the credential is accepted provisionally and can be retried later.
    Unverified { detail: String },
}

/// The externally visible outcome of a successful credential check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderCredentialStatus {
    Valid,
    Unverified,
}

impl ProviderCredentialStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Valid => "valid",
            Self::Unverified => "unverified",
        }
    }
}

/// Async credential validator injected into the settings service.
#[async_trait]
pub trait ProviderCredentialValidator: Send + Sync {
    /// Check `key` for `provider` without persisting or logging it.
    async fn validate(&self, provider: ProviderCredential, key: &str) -> CredentialCheck;
}

/// The last recorded outcome for a provider credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialDisposition {
    Valid,
    Unverified,
    Rejected,
}

impl CredentialDisposition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Valid => "valid",
            Self::Unverified => "unverified",
            Self::Rejected => "rejected",
        }
    }

    /// Whether the credential may be installed in the gateway. Unverified
    /// credentials are accepted provisionally; rejected ones are omitted.
    pub fn accepted(self) -> bool {
        !matches!(self, Self::Rejected)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderGatewayStatus {
    pub pending: bool,
    pub error: Option<String>,
}

#[derive(Default)]
struct ProviderCredentialStateInner {
    credentials: HashMap<ProviderCredential, (String, CredentialDisposition)>,
    gateway_pending: bool,
    gateway_error: Option<String>,
}

/// Shared memory of the last credential outcome per provider and the hot
/// gateway rebuild state. The settings service records pre-persist validation
/// results, and the hot gateway runtime consults them so a key is validated
/// once per change, a rejected key at boot never blocks unrelated rebuilds,
/// and the settings surface can report effective credential status plus any
/// rebuild failure.
#[derive(Default)]
pub struct ProviderCredentialState {
    inner: Mutex<ProviderCredentialStateInner>,
}

impl ProviderCredentialState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&self, provider: ProviderCredential, key: &str, check: &CredentialCheck) {
        let disposition = match check {
            CredentialCheck::Valid => CredentialDisposition::Valid,
            CredentialCheck::Unverified { .. } => CredentialDisposition::Unverified,
            CredentialCheck::Invalid { .. } => CredentialDisposition::Rejected,
        };
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .credentials
            .insert(provider, (key.to_owned(), disposition));
    }

    pub fn lookup(&self, provider: ProviderCredential, key: &str) -> Option<CredentialDisposition> {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner
            .credentials
            .get(&provider)
            .filter(|(known, _)| known == key)
            .map(|(_, disposition)| *disposition)
    }

    /// Record that a provider-config change is about to rebuild the gateway.
    /// A fresh change supersedes any previous error while it is being applied.
    pub fn begin_rebuild(&self) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.gateway_pending = true;
        inner.gateway_error = None;
    }

    /// Finish the latest gateway rebuild. `error` is a generic admin-facing
    /// message; it must never contain provider-supplied detail or credentials.
    pub fn finish_rebuild(&self, error: Option<String>) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.gateway_pending = false;
        inner.gateway_error = error;
    }

    pub fn gateway_status(&self) -> ProviderGatewayStatus {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ProviderGatewayStatus {
            pending: inner.gateway_pending,
            error: inner.gateway_error.clone(),
        }
    }
}

/// Production validator backed by transient TMDb/TVDb provider instances.
///
/// Each check builds a fresh provider using the library's fixed base URL; no
/// caller-supplied URL ever enters the request path.
#[derive(Debug, Default, Clone, Copy)]
pub struct LiveProviderCredentialValidator;

impl LiveProviderCredentialValidator {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl ProviderCredentialValidator for LiveProviderCredentialValidator {
    async fn validate(&self, provider: ProviderCredential, key: &str) -> CredentialCheck {
        match provider {
            ProviderCredential::Tmdb => {
                let pacers = ProviderPacerRegistry::new();
                match TmdbProvider::new(key.to_owned(), None, &pacers) {
                    Ok(provider) => credential_check(provider.validate_credentials().await),
                    Err(error) => CredentialCheck::Unverified {
                        detail: error.to_string(),
                    },
                }
            }
            ProviderCredential::Tvdb => match TvdbProvider::new(key.to_owned()) {
                Ok(provider) => credential_check(provider.validate_credentials().await),
                Err(error) => CredentialCheck::Unverified {
                    detail: error.to_string(),
                },
            },
        }
    }
}

fn credential_check(result: Result<(), ProviderError>) -> CredentialCheck {
    match result {
        Ok(()) => CredentialCheck::Valid,
        Err(ProviderError::InvalidCredentials(detail)) => CredentialCheck::Invalid { detail },
        Err(error) => CredentialCheck::Unverified {
            detail: error.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_credential_parses_and_maps_setting_keys() {
        assert_eq!(
            ProviderCredential::parse("tmdb"),
            Some(ProviderCredential::Tmdb)
        );
        assert_eq!(
            ProviderCredential::parse("tvdb"),
            Some(ProviderCredential::Tvdb)
        );
        assert_eq!(ProviderCredential::parse("tvmaze"), None);
        assert_eq!(
            ProviderCredential::from_setting_key("providers.tmdb.key"),
            Some(ProviderCredential::Tmdb)
        );
        assert_eq!(
            ProviderCredential::from_setting_key("providers.tvdb.key"),
            Some(ProviderCredential::Tvdb)
        );
        assert_eq!(ProviderCredential::from_setting_key("server.name"), None);
        assert_eq!(ProviderCredential::Tmdb.setting_key(), "providers.tmdb.key");
        assert_eq!(ProviderCredential::Tvdb.setting_key(), "providers.tvdb.key");
    }

    #[test]
    fn credential_state_records_and_matches_exact_keys() {
        let state = ProviderCredentialState::new();
        assert_eq!(state.lookup(ProviderCredential::Tmdb, "key"), None);
        state.record(ProviderCredential::Tmdb, "key", &CredentialCheck::Valid);
        assert_eq!(
            state.lookup(ProviderCredential::Tmdb, "key"),
            Some(CredentialDisposition::Valid)
        );
        assert_eq!(state.lookup(ProviderCredential::Tmdb, "other"), None);
        state.record(
            ProviderCredential::Tvdb,
            "soft",
            &CredentialCheck::Unverified {
                detail: "timeout".into(),
            },
        );
        assert_eq!(
            state.lookup(ProviderCredential::Tvdb, "soft"),
            Some(CredentialDisposition::Unverified)
        );
        state.record(
            ProviderCredential::Tmdb,
            "bad",
            &CredentialCheck::Invalid {
                detail: "rejected".into(),
            },
        );
        assert_eq!(
            state.lookup(ProviderCredential::Tmdb, "bad"),
            Some(CredentialDisposition::Rejected)
        );
    }

    #[test]
    fn credential_state_tracks_gateway_rebuild_status() {
        let state = ProviderCredentialState::new();
        assert_eq!(
            state.gateway_status(),
            ProviderGatewayStatus {
                pending: false,
                error: None
            }
        );
        state.begin_rebuild();
        assert!(state.gateway_status().pending);
        state.finish_rebuild(Some("provider config rejected".to_owned()));
        let status = state.gateway_status();
        assert!(!status.pending);
        assert_eq!(status.error.as_deref(), Some("provider config rejected"));

        state.begin_rebuild();
        assert!(state.gateway_status().pending);
        assert_eq!(state.gateway_status().error, None);
        state.finish_rebuild(None);
        assert_eq!(
            state.gateway_status(),
            ProviderGatewayStatus {
                pending: false,
                error: None
            }
        );
    }

    #[test]
    fn provider_error_maps_to_tri_state_check() {
        assert_eq!(credential_check(Ok(())), CredentialCheck::Valid);
        assert_eq!(
            credential_check(Err(ProviderError::InvalidCredentials("bad key".into()))),
            CredentialCheck::Invalid {
                detail: "bad key".into()
            }
        );
        assert_eq!(
            credential_check(Err(ProviderError::ProviderFailure("timeout".into()))),
            CredentialCheck::Unverified {
                detail: "provider failure: timeout".into()
            }
        );
        assert_eq!(
            credential_check(Err(ProviderError::RateLimited("slow down".into()))),
            CredentialCheck::Unverified {
                detail: "rate limited: slow down".into()
            }
        );
    }
}
