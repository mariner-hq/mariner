//! Live credential checks for keyed metadata providers.
//!
//! Validation constructs a transient provider against the provider's fixed
//! base URL. Callers inject a [`ProviderCredentialValidator`] into the settings
//! service so the HTTP boundary and the persistence path share one decision.
//! The key is never logged or echoed by this module.

use async_trait::async_trait;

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
