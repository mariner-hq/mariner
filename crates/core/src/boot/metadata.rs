use std::{collections::HashMap, sync::Arc};

use crate::config::ProvidersConfig;
use mariner_providers::{Gateway, MatchProvider, ProviderPacerRegistry, keyless_match_provider};

/// Both live entry points supply the keyed providers they successfully
/// initialized. Keyless clients are constructed once, on first enabled use.
pub fn build_match_gateway(
    config: &ProvidersConfig,
    mut registry: HashMap<&str, Arc<dyn MatchProvider>>,
    pacers: ProviderPacerRegistry,
) -> Gateway {
    let mut gateway = Gateway::new().with_pacer_registry(pacers.clone());
    for (lt, cfg) in config.enabled_pipelines() {
        let mut chain = Vec::new();
        for entry in cfg.match_providers {
            if let Some(provider) = registry.get(entry.name.as_str()) {
                chain.push(Arc::clone(provider));
                continue;
            }
            match keyless_match_provider(&entry.name, &pacers) {
                Ok(Some(provider)) => {
                    chain.push(Arc::clone(&provider));
                    registry.insert(provider.name(), provider);
                }
                Ok(None) => {}
                Err(error) => tracing::warn!(provider = entry.name, %error, "provider init failed"),
            }
        }
        if !chain.is_empty() {
            gateway = gateway.with_match_providers(lt, chain);
        }
    }
    gateway
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LibraryType;

    #[tokio::test]
    async fn no_keys_only_installs_enabled_keyless_matches() {
        let cfg: ProvidersConfig = toml::from_str(
            r#"
            [tvmaze]
            enabled = true
            [music]
            match_providers = [{name="musicbrainz", enabled=false}, {name="itunes"}]
        "#,
        )
        .unwrap();
        let gateway = build_match_gateway(&cfg, HashMap::new(), ProviderPacerRegistry::new());
        assert_eq!(gateway.default_provider_for(&LibraryType::Movie), None);
        assert_eq!(
            gateway.default_provider_for(&LibraryType::Tv).as_deref(),
            Some("tvmaze")
        );
        assert_eq!(
            gateway.default_provider_for(&LibraryType::Music).as_deref(),
            Some("itunes")
        );
    }
}
