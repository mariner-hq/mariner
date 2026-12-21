//! Canonical genre taxonomy: one stable concept per genre across metadata
//! providers and enrichment languages.
//!
//! The catalog is code-owned so every build ships the same keys and canonical
//! English display names. Localized display labels live in the clients' i18n
//! catalogs keyed by these stable keys. Provider responses are mapped to a
//! concept by provider-native id where the provider has a stable id space
//! (TMDb), then by normalized canonical name. Provider genres outside the
//! catalog materialize as open-tail concepts whose key is derived from the
//! normalized name.

/// One canonical genre concept with its stable key and canonical English name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GenreConcept {
    pub key: &'static str,
    pub name: &'static str,
}

/// A resolved genre: stable key and canonical English display name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedGenre {
    pub key: String,
    pub name: String,
}

/// Every catalog concept, in stable display order. Never reorder keys in place;
/// append new concepts and keep keys immutable.
pub const GENRE_CONCEPTS: &[GenreConcept] = &[
    GenreConcept {
        key: "action",
        name: "Action",
    },
    GenreConcept {
        key: "adventure",
        name: "Adventure",
    },
    GenreConcept {
        key: "animation",
        name: "Animation",
    },
    GenreConcept {
        key: "comedy",
        name: "Comedy",
    },
    GenreConcept {
        key: "crime",
        name: "Crime",
    },
    GenreConcept {
        key: "documentary",
        name: "Documentary",
    },
    GenreConcept {
        key: "drama",
        name: "Drama",
    },
    GenreConcept {
        key: "family",
        name: "Family",
    },
    GenreConcept {
        key: "fantasy",
        name: "Fantasy",
    },
    GenreConcept {
        key: "history",
        name: "History",
    },
    GenreConcept {
        key: "horror",
        name: "Horror",
    },
    GenreConcept {
        key: "music",
        name: "Music",
    },
    GenreConcept {
        key: "mystery",
        name: "Mystery",
    },
    GenreConcept {
        key: "romance",
        name: "Romance",
    },
    GenreConcept {
        key: "science_fiction",
        name: "Science Fiction",
    },
    GenreConcept {
        key: "tv_movie",
        name: "TV Movie",
    },
    GenreConcept {
        key: "thriller",
        name: "Thriller",
    },
    GenreConcept {
        key: "war",
        name: "War",
    },
    GenreConcept {
        key: "western",
        name: "Western",
    },
    GenreConcept {
        key: "action_adventure",
        name: "Action & Adventure",
    },
    GenreConcept {
        key: "kids",
        name: "Kids",
    },
    GenreConcept {
        key: "news",
        name: "News",
    },
    GenreConcept {
        key: "reality",
        name: "Reality",
    },
    GenreConcept {
        key: "sci_fi_fantasy",
        name: "Sci-Fi & Fantasy",
    },
    GenreConcept {
        key: "soap",
        name: "Soap Opera",
    },
    GenreConcept {
        key: "talk",
        name: "Talk Shows",
    },
    GenreConcept {
        key: "war_politics",
        name: "War & Politics",
    },
    GenreConcept {
        key: "suspense",
        name: "Suspense",
    },
    GenreConcept {
        key: "mini_series",
        name: "Mini-Series",
    },
    GenreConcept {
        key: "anime",
        name: "Anime",
    },
    GenreConcept {
        key: "children",
        name: "Children",
    },
    GenreConcept {
        key: "game_show",
        name: "Game Show",
    },
];

/// Lowercase, collapse each non-alphanumeric run to one space, then trim — so
/// "Science Fiction" and "Science-Fiction" match.
pub fn normalize_genre_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut pending_space = false;
    for ch in name.chars().flat_map(char::to_lowercase) {
        if ch.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(ch);
        } else {
            pending_space = true;
        }
    }
    out
}

/// Deterministic, API-safe key for a genre outside the compiled catalog.
///
/// Open-tail keys are namespaced `open_` so they can never collide with a
/// catalog key. ASCII labels keep a readable slug (`open_shoegaze`); labels
/// containing non-ASCII characters fall back to a deterministic FNV-1a hash so
/// the key stays ASCII and URL-safe; empty labels share `open_unknown`.
pub fn open_tail_genre_key(name: &str) -> String {
    let normalized = normalize_genre_name(name);
    if normalized.is_empty() {
        return "open_unknown".to_owned();
    }
    if normalized
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == ' ')
    {
        return format!("open_{}", normalized.replace(' ', "_"));
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in normalized.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("open_{hash:016x}")
}

/// Look up a catalog concept by its stable key.
pub fn concept_by_key(key: &str) -> Option<&'static GenreConcept> {
    GENRE_CONCEPTS.iter().find(|concept| concept.key == key)
}

/// Map a canonical English display name (or a known spelling variant) to a
/// catalog key. Returns `None` for freeform genres.
pub fn canonical_key_for_name(name: &str) -> Option<&'static str> {
    let normalized = normalize_genre_name(name);
    if normalized.is_empty() {
        return None;
    }
    for concept in GENRE_CONCEPTS {
        if normalize_genre_name(concept.name) == normalized {
            return Some(concept.key);
        }
    }
    match normalized.as_str() {
        "sci fi" => Some("science_fiction"),
        "scifi" => Some("science_fiction"),
        "childrens" | "children s" => Some("children"),
        _ => None,
    }
}

/// Resolve one provider genre to its canonical key and display name.
///
/// A provider that maps its own stable native ids supplies the matching
/// catalog key as a hint; otherwise the normalized canonical name is matched.
/// Anything outside the catalog becomes an open-tail concept: its key is the
/// deterministic `open_*` key and its display name is the provider's trimmed
/// label (used as the English fallback until a translation exists).
pub fn resolve_genre(canonical_key_hint: Option<&str>, name: &str) -> ResolvedGenre {
    if let Some(concept) = canonical_key_hint.and_then(concept_by_key) {
        return ResolvedGenre {
            key: concept.key.to_owned(),
            name: concept.name.to_owned(),
        };
    }
    if let Some(key) = canonical_key_for_name(name)
        && let Some(concept) = concept_by_key(key)
    {
        return ResolvedGenre {
            key: concept.key.to_owned(),
            name: concept.name.to_owned(),
        };
    }
    let trimmed = name.trim();
    let display_name = if trimmed.is_empty() {
        "Unknown".to_owned()
    } else {
        trimmed.to_owned()
    };
    ResolvedGenre {
        key: open_tail_genre_key(&display_name),
        name: display_name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_has_unique_keys_and_names() {
        let mut keys = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        for concept in GENRE_CONCEPTS {
            assert!(keys.insert(concept.key), "duplicate key {}", concept.key);
            assert!(
                names.insert(normalize_genre_name(concept.name)),
                "duplicate name {}",
                concept.name
            );
        }
    }

    #[test]
    fn provider_id_hint_resolves_independently_of_localized_name() {
        assert_eq!(
            resolve_genre(Some("action"), "حركة").key,
            "action",
            "a provider-mapped id is Action even with an Arabic display name"
        );
        assert_eq!(
            resolve_genre(Some("thriller"), "إثارة").key,
            "thriller",
            "Arabic إثارة is Thriller, not Horror"
        );
        assert_eq!(resolve_genre(Some("horror"), "Horror").key, "horror");
        assert_eq!(
            resolve_genre(Some("sci_fi_fantasy"), "Sci-Fi & Fantasy").key,
            "sci_fi_fantasy"
        );
    }

    #[test]
    fn names_and_spelling_variants_resolve_cross_provider() {
        assert_eq!(
            resolve_genre(None, "Science-Fiction").key,
            "science_fiction"
        );
        assert_eq!(
            resolve_genre(None, "Science Fiction").key,
            "science_fiction"
        );
        assert_eq!(resolve_genre(None, "Sci-Fi").key, "science_fiction");
    }

    #[test]
    fn provider_specific_genres_become_open_tail_concepts() {
        let ascii = resolve_genre(None, "Shoegaze");
        assert_eq!(ascii.key, "open_shoegaze");
        assert_eq!(ascii.name, "Shoegaze");

        let arabic = resolve_genre(None, "حركة");
        assert!(arabic.key.starts_with("open_"));
        assert!(
            arabic
                .key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        );
        assert_eq!(arabic.name, "حركة");

        let empty = resolve_genre(None, "   ");
        assert_eq!(empty.key, "open_unknown");
        assert_eq!(empty.name, "Unknown");
    }

    #[test]
    fn catalog_concepts_keep_similar_provider_specific_genres_separate() {
        assert_ne!(
            resolve_genre(None, "Suspense").key,
            resolve_genre(None, "Thriller").key
        );
        assert_ne!(
            resolve_genre(None, "Anime").key,
            resolve_genre(None, "Animation").key
        );
    }
}
