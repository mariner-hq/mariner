use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Provider configuration types
// ---------------------------------------------------------------------------

/// Per-library-type provider pipeline configuration.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ProvidersConfig {
    #[serde(default)]
    pub movie: LibraryProviderConfig,
    #[serde(default)]
    pub tv: LibraryProviderConfig,
    #[serde(default)]
    pub music: LibraryProviderConfig,
}

impl ProvidersConfig {
    /// Apply environment variable overrides. Call after deserialization.
    pub fn finalize(&mut self) {
        self.apply_env_overrides();
    }

    fn apply_env_overrides(&mut self) {
        use mariner_db::models::LibraryType;
        let overrides: &[(&str, &str)] = &[
            ("tmdb", "MARINER_PROVIDERS__TMDB__KEY"),
            ("tvdb", "MARINER_PROVIDERS__TVDB__KEY"),
        ];
        for (name, env_key) in overrides {
            if let Ok(val) = std::env::var(env_key) {
                for lt in [LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
                    // Materialize the default pipeline first: `effective` returns
                    // `builtin_defaults` when the raw lists are empty, and the env
                    // key must land on the providers the server actually builds.
                    // Otherwise a bare `MARINER_PROVIDERS__TMDB__KEY` (no
                    // mariner.toml) is applied to an empty list and silently
                    // dropped when `effective` substitutes the defaults.
                    let mut cfg = self.effective(&lt);
                    for entry in &mut cfg.match_providers {
                        if entry.name == *name {
                            entry.key = Some(val.clone());
                        }
                    }
                    let target = match lt {
                        LibraryType::Movie => &mut self.movie,
                        LibraryType::Tv => &mut self.tv,
                        LibraryType::Music => &mut self.music,
                        _ => unreachable!(),
                    };
                    *target = cfg;
                }
            }
        }
    }

    /// Whether a named provider is enabled in its library-type pipeline
    /// (defaults to `true` when the entry is unknown/absent).
    pub fn provider_enabled(&self, name: &str) -> bool {
        use mariner_db::models::LibraryType;
        for lt in [LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
            let cfg = self.effective(&lt);
            if let Some(entry) = cfg.match_providers.iter().find(|e| e.name == name) {
                return entry.enabled;
            }
        }
        true
    }

    /// Enable/disable a named provider across every library type.
    /// Materializes the effective pipeline first (same reason as
    /// `set_provider_key`).
    pub fn set_provider_enabled(&mut self, name: &str, enabled: bool) {
        use mariner_db::models::LibraryType;
        for lt in [LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
            let mut cfg = self.effective(&lt);
            for entry in &mut cfg.match_providers {
                if entry.name == name {
                    entry.enabled = enabled;
                }
            }
            let target = match lt {
                LibraryType::Movie => &mut self.movie,
                LibraryType::Tv => &mut self.tv,
                LibraryType::Music => &mut self.music,
                _ => unreachable!(),
            };
            *target = cfg;
        }
    }

    /// The configured API key for a named provider (first non-empty across
    /// library types), if any. Backs the editable `providers.<name>.key`
    /// settings.
    pub fn provider_key(&self, name: &str) -> Option<String> {
        use mariner_db::models::LibraryType;
        for lt in [LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
            let cfg = self.effective(&lt);
            if let Some(entry) = cfg.match_providers.iter().find(|e| e.name == name) {
                if let Some(key) = &entry.key {
                    if !key.is_empty() {
                        return Some(key.clone());
                    }
                }
            }
        }
        None
    }

    /// Set (or clear, with `None`) the API key for a named provider across
    /// every library type. Materializes the effective pipeline first so a
    /// default-only install lands the key on the providers it actually builds
    /// (same reason as `apply_env_overrides`).
    pub fn set_provider_key(&mut self, name: &str, key: Option<String>) {
        use mariner_db::models::LibraryType;
        for lt in [LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
            let mut cfg = self.effective(&lt);
            for entry in &mut cfg.match_providers {
                if entry.name == name {
                    entry.key = key.clone();
                }
            }
            let target = match lt {
                LibraryType::Movie => &mut self.movie,
                LibraryType::Tv => &mut self.tv,
                LibraryType::Music => &mut self.music,
                _ => unreachable!(),
            };
            *target = cfg;
        }
    }

    /// Get the effective pipeline for a library type. Uses defaults if empty.
    pub fn effective(&self, lt: &mariner_db::models::LibraryType) -> LibraryProviderConfig {
        use mariner_db::models::LibraryType;
        let raw = match lt {
            LibraryType::Movie => &self.movie,
            LibraryType::Tv => &self.tv,
            LibraryType::Music => &self.music,
            _ => return LibraryProviderConfig::default(),
        };
        if !raw.match_providers.is_empty()
            || !raw.field_enrichers.is_empty()
            || !raw.artwork_fetchers.is_empty()
        {
            raw.clone()
        } else {
            Self::builtin_defaults(*lt)
        }
    }

    /// Hardcoded default provider pipelines.
    pub fn builtin_defaults(lt: mariner_db::models::LibraryType) -> LibraryProviderConfig {
        use mariner_db::models::LibraryType;
        let e = |name: &str| ProviderEntry {
            name: name.to_string(),
            enabled: true,
            key: None,
            kind: None,
        };
        let w = || e("wikipedia");
        match lt {
            LibraryType::Movie => LibraryProviderConfig {
                match_providers: vec![e("tmdb"), e("tvdb")],
                field_enrichers: vec![w()],
                artwork_fetchers: vec![],
            },
            LibraryType::Tv => LibraryProviderConfig {
                match_providers: vec![e("tvdb"), e("tmdb")],
                field_enrichers: vec![w()],
                artwork_fetchers: vec![],
            },
            LibraryType::Music => LibraryProviderConfig {
                match_providers: vec![e("musicbrainz"), e("itunes")],
                field_enrichers: vec![w()],
                artwork_fetchers: vec![],
            },
            _ => LibraryProviderConfig::default(),
        }
    }
}

/// Provider configuration for a single library type.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct LibraryProviderConfig {
    #[serde(default)]
    pub match_providers: Vec<ProviderEntry>,
    #[serde(default)]
    pub field_enrichers: Vec<ProviderEntry>,
    #[serde(default)]
    pub artwork_fetchers: Vec<ProviderEntry>,
}

/// A single provider entry.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ProviderEntry {
    pub name: String,
    /// Whether this provider is active in the pipeline. A disabled provider
    /// stays in the config (so it can be re-enabled) but is never constructed.
    /// Defaults to `true` for backward compatibility.
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

fn default_true() -> bool {
    true
}
