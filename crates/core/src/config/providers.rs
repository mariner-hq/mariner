use mariner_db::models::LibraryType;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct TvmazeConfig {
    #[serde(default)]
    pub enabled: bool,
}

/// Per-library-type provider pipeline configuration.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ProvidersConfig {
    #[serde(default)]
    pub movie: LibraryProviderConfig,
    #[serde(default)]
    pub tv: LibraryProviderConfig,
    #[serde(default)]
    pub tvmaze: TvmazeConfig,
    #[serde(default)]
    pub music: LibraryProviderConfig,
}

impl ProvidersConfig {
    pub fn finalize(&mut self) {
        self.apply_env_overrides();
    }

    fn apply_env_overrides(&mut self) {
        let overrides: &[(&str, &str)] = &[
            ("tmdb", "MARINER_PROVIDERS__TMDB__KEY"),
            ("tvdb", "MARINER_PROVIDERS__TVDB__KEY"),
        ];
        for (name, env_key) in overrides {
            if let Ok(val) = std::env::var(env_key) {
                for lt in [LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
                    // Materialize the default pipeline first, or a bare env key
                    // lands on an empty list and is dropped when `effective`
                    // substitutes the defaults.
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
                        _ => continue,
                    };
                    *target = cfg;
                }
            }
        }
    }

    /// Whether a named provider is enabled; unknown/absent defaults to `true`.
    pub fn provider_enabled(&self, name: &str) -> bool {
        if name == "tvmaze" {
            return self.enabled_pipelines().any(|(lt, cfg)| {
                lt == LibraryType::Tv
                    && cfg
                        .match_providers
                        .iter()
                        .any(|entry| entry.name == "tvmaze")
            });
        }
        let mut entries = self
            .pipelines()
            .flat_map(|(_, cfg)| cfg.match_providers.into_iter().chain(cfg.field_enrichers))
            .filter(|entry| entry.name == name)
            .peekable();
        entries.peek().is_none() || entries.any(|entry| entry.enabled)
    }

    /// Enable/disable a named provider across every library type, materializing
    /// the effective pipeline first (same reason as `set_provider_key`).
    pub fn set_provider_enabled(&mut self, name: &str, enabled: bool) {
        if name == "tvmaze" {
            self.tvmaze.enabled = enabled;
            if enabled {
                // The settings toggle is authoritative: clear any explicit
                // per-library disabled entry so the effective state matches.
                let mut cfg = self.effective(&LibraryType::Tv);
                let mut changed = false;
                for entry in &mut cfg.match_providers {
                    if entry.name == "tvmaze" && !entry.enabled {
                        entry.enabled = true;
                        changed = true;
                    }
                }
                if changed {
                    self.tv = cfg;
                }
            }
            return;
        }
        for lt in [LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
            let mut cfg = self.effective(&lt);
            for entry in cfg
                .match_providers
                .iter_mut()
                .chain(&mut cfg.field_enrichers)
            {
                if entry.name == name {
                    entry.enabled = enabled;
                }
            }
            let target = match lt {
                LibraryType::Movie => &mut self.movie,
                LibraryType::Tv => &mut self.tv,
                LibraryType::Music => &mut self.music,
                _ => continue,
            };
            *target = cfg;
        }
    }

    /// The first non-empty configured key for a named provider across library
    /// types; backs the editable `providers.<name>.key` settings.
    pub fn provider_key(&self, name: &str) -> Option<String> {
        self.key_for(name, false)
    }

    /// Set (or clear) the API key across every library type, materializing the
    /// effective pipeline first (same reason as `apply_env_overrides`).
    pub fn set_provider_key(&mut self, name: &str, key: Option<String>) {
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
                _ => continue,
            };
            *target = cfg;
        }
    }

    fn pipelines(&self) -> impl Iterator<Item = (LibraryType, LibraryProviderConfig)> {
        [LibraryType::Movie, LibraryType::Tv, LibraryType::Music]
            .into_iter()
            .map(|lt| (lt, self.effective(&lt)))
    }

    /// Resolve runtime chains separately from editable entries so disabling a
    /// provider never drops its key or reactivates the built-in defaults.
    pub fn enabled_pipelines(&self) -> impl Iterator<Item = (LibraryType, LibraryProviderConfig)> {
        self.pipelines().map(|(lt, mut cfg)| {
            let fallback = lt == LibraryType::Tv
                && self.tvmaze.enabled
                && !cfg
                    .match_providers
                    .iter()
                    .any(|e| e.name == "tvmaze" && !e.enabled);
            cfg.match_providers
                .retain(|e| e.enabled && e.name != "tvmaze");
            cfg.field_enrichers.retain(|e| e.enabled);
            cfg.artwork_fetchers.retain(|e| e.enabled);
            if fallback {
                cfg.match_providers.push(ProviderEntry::enabled("tvmaze"));
            }
            (lt, cfg)
        })
    }

    pub fn enabled_key(&self, name: &str) -> Option<String> {
        self.key_for(name, true)
    }

    fn key_for(&self, name: &str, enabled_only: bool) -> Option<String> {
        self.pipelines()
            .flat_map(|(_, cfg)| cfg.match_providers)
            .filter(|e| e.name == name && (!enabled_only || e.enabled))
            .filter_map(|e| e.key)
            .find(|key| !key.trim().is_empty())
    }

    pub fn effective(&self, lt: &LibraryType) -> LibraryProviderConfig {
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

    pub fn builtin_defaults(lt: LibraryType) -> LibraryProviderConfig {
        let e = ProviderEntry::enabled;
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

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct LibraryProviderConfig {
    #[serde(default)]
    pub match_providers: Vec<ProviderEntry>,
    #[serde(default)]
    pub field_enrichers: Vec<ProviderEntry>,
    #[serde(default)]
    pub artwork_fetchers: Vec<ProviderEntry>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct ProviderEntry {
    pub name: String,
    /// A disabled provider stays in config but is never constructed. Defaults
    /// to `true` for backward compatibility.
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

impl std::fmt::Debug for ProviderEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderEntry")
            .field("name", &self.name)
            .field("enabled", &self.enabled)
            .field("key", &self.key.as_ref().map(|_| "<redacted>"))
            .field("kind", &self.kind)
            .finish()
    }
}

impl ProviderEntry {
    fn enabled(name: &str) -> Self {
        Self {
            name: name.into(),
            enabled: true,
            key: None,
            kind: None,
        }
    }
}

fn default_true() -> bool {
    true
}
