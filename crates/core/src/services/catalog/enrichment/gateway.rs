//! Hot-swappable gateway snapshot shared by the enrichment service and the
//! provider rebuild hook.

use mariner_providers::gateway::Gateway;
use std::sync::{Arc, RwLock};

/// A shared pointer to the current provider gateway.
///
/// Every resolve takes a snapshot (`Arc<Gateway>`) before awaiting, so a swap
/// affects only the next lookup and in-flight work finishes on the gateway it
/// started with.
#[derive(Clone)]
pub struct GatewayHandle {
    current: Arc<RwLock<Arc<Gateway>>>,
}

impl std::fmt::Debug for GatewayHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayHandle")
            .field("current", &"<gateway>")
            .finish()
    }
}

impl GatewayHandle {
    pub fn new(gateway: Gateway) -> Self {
        Self {
            current: Arc::new(RwLock::new(Arc::new(gateway))),
        }
    }

    /// Snapshot the current gateway. Callers hold this `Arc` for one lookup so
    /// a concurrent swap cannot change providers mid-resolve.
    pub fn snapshot(&self) -> Arc<Gateway> {
        self.current
            .read()
            .unwrap_or_else(|poisoned| {
                tracing::error!("gateway handle read lock poisoned — recovering");
                poisoned.into_inner()
            })
            .clone()
    }

    /// Install a rebuilt gateway; existing snapshots keep the previous one
    /// until their last holder drops.
    pub fn replace(&self, gateway: Gateway) {
        *self.current.write().unwrap_or_else(|poisoned| {
            tracing::error!("gateway handle write lock poisoned — recovering");
            poisoned.into_inner()
        }) = Arc::new(gateway);
    }
}

impl From<Gateway> for GatewayHandle {
    fn from(gateway: Gateway) -> Self {
        Self::new(gateway)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mariner_providers::{MatchProvider, ProviderError, ProviderMetadata, ProviderSearchResult};
    use mariner_types::{LibraryType, ParsedFilename};

    struct NamedProvider {
        name: &'static str,
        result_title: &'static str,
    }

    #[async_trait::async_trait]
    impl MatchProvider for NamedProvider {
        fn name(&self) -> &'static str {
            self.name
        }

        async fn search(
            &self,
            _query: &str,
            _library_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![ProviderSearchResult {
                provider_id: "id-1".into(),
                title: "Movie".into(),
                year: Some(2021),
                media_type: mariner_providers::ProviderMediaType::Movie,
                poster_url: None,
            }])
        }

        async fn fetch_details(
            &self,
            provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            Ok(ProviderMetadata {
                provider_id: provider_id.into(),
                title: self.result_title.into(),
                year: Some(2021),
                media_type: mariner_providers::ProviderMediaType::Movie,
                provider: self.name.into(),
                ..Default::default()
            })
        }
    }

    fn gateway_with(name: &'static str, title: &'static str) -> Gateway {
        Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(NamedProvider {
                name,
                result_title: title,
            })],
        )
    }

    fn parsed_movie() -> ParsedFilename {
        ParsedFilename {
            title: "Movie".into(),
            year: Some(2021),
            season: None,
            episodes: vec![],
            album_hint: None,
            artist_hint: None,
            track_number: None,
        }
    }

    #[tokio::test]
    async fn snapshot_keeps_old_gateway_after_replace() {
        let handle = GatewayHandle::new(gateway_with("old", "Old Title"));
        let old = handle.snapshot();
        handle.replace(gateway_with("new", "New Title"));

        let old_meta = old
            .resolve(&parsed_movie(), &LibraryType::Movie)
            .await
            .expect("old snapshot resolves");
        assert_eq!(old_meta.title, "Old Title");
        assert_eq!(handle.snapshot().match_provider_names(), vec!["new"]);
    }
}
