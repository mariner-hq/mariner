use std::{collections::HashMap, sync::Arc};

use crate::config::{Config, ProvidersConfig};
use mariner_providers::{
    FieldEnricher, Gateway, MatchProvider, ProviderPacerRegistry, TmdbProvider, TvdbProvider,
    WikipediaEnricher, keyless_match_provider,
};

/// The validated credentials the gateway builder installs for keyed match
/// providers. `None` means the provider was disabled, unkeyed, or rejected.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GatewayKeys {
    pub tmdb: Option<String>,
    pub tvdb: Option<String>,
}

impl GatewayKeys {
    pub(crate) fn from_config(config: &Config) -> Self {
        Self {
            tmdb: config.providers.enabled_key("tmdb"),
            tvdb: config.providers.enabled_key("tvdb"),
        }
    }
}

/// Build the full metadata gateway (keyed match providers, keyless pipelines,
/// and field enrichers) from resolved config and the shared pacer registry.
///
/// Boot and the hot provider-config rebuild both call this builder, so their
/// pipeline composition cannot drift.
pub fn build_gateway(config: &Config, pacers: ProviderPacerRegistry) -> Gateway {
    build_gateway_with_keys(config, &GatewayKeys::from_config(config), pacers)
}

pub(crate) fn build_gateway_with_keys(
    config: &Config,
    keys: &GatewayKeys,
    pacers: ProviderPacerRegistry,
) -> Gateway {
    // Only configured providers are built: never insert a NotFound placeholder,
    // which would still count as a hit and get logged.
    let mut match_registry: HashMap<&'static str, Arc<dyn MatchProvider>> = HashMap::new();

    if let Some(key) = keys.tmdb.clone() {
        match TmdbProvider::new(
            key,
            Some(config.enrichment.metadata_language.clone()),
            &pacers,
        ) {
            Ok(provider) => {
                tracing::info!(
                    "TMDb provider configured (language={})",
                    config.enrichment.metadata_language
                );
                match_registry.insert("tmdb", Arc::new(provider));
            }
            Err(error) => tracing::warn!("TMDb provider init failed — skipped: {error}"),
        }
    }

    if let Some(key) = keys.tvdb.clone() {
        match TvdbProvider::new(key) {
            Ok(provider) => {
                tracing::info!("TVDb provider configured");
                match_registry.insert("tvdb", Arc::new(provider));
            }
            Err(error) => tracing::warn!("TVDb provider init failed — skipped: {error}"),
        }
    }

    let mut enricher_registry: HashMap<&'static str, Arc<dyn FieldEnricher>> = HashMap::new();
    if config
        .providers
        .enabled_pipelines()
        .any(|(_, cfg)| cfg.field_enrichers.iter().any(|e| e.name == "wikipedia"))
    {
        match WikipediaEnricher::new(
            config.server.public_url.as_deref(),
            Some(&config.enrichment.metadata_language),
        ) {
            Ok(enricher) => {
                tracing::info!(
                    "Wikipedia enricher configured (language={})",
                    config.enrichment.metadata_language
                );
                enricher_registry.insert("wikipedia", Arc::new(enricher));
            }
            Err(error) => tracing::warn!("Wikipedia enricher init failed — skipped: {error}"),
        }
    }

    let mut gateway = build_match_gateway(&config.providers, match_registry, pacers);
    for (library_type, cfg) in config.providers.enabled_pipelines() {
        let field_chain: Vec<Arc<dyn FieldEnricher>> = cfg
            .field_enrichers
            .iter()
            .filter_map(|entry| enricher_registry.get(entry.name.as_str()).cloned())
            .collect();
        if !field_chain.is_empty() {
            gateway = gateway.with_field_enrichers(library_type, field_chain);
        }
    }
    gateway
}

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
