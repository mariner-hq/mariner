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

/// Deterministic slug key for a genre name outside the catalog.
pub fn genre_key_from_name(name: &str) -> String {
    let normalized = normalize_genre_name(name);
    let key = normalized.replace(' ', "_");
    if key.is_empty() {
        "unknown".to_owned()
    } else {
        key
    }
}

/// Look up a catalog concept by its stable key.
pub fn concept_by_key(key: &str) -> Option<&'static GenreConcept> {
    GENRE_CONCEPTS.iter().find(|concept| concept.key == key)
}

/// TMDb's published language-independent genre ids. Movie and TV ids overlap
/// only where the concept is the same; the shared ids are listed once.
pub fn tmdb_genre_key(provider_id: &str) -> Option<&'static str> {
    match provider_id {
        "28" => Some("action"),
        "12" => Some("adventure"),
        "16" => Some("animation"),
        "35" => Some("comedy"),
        "80" => Some("crime"),
        "99" => Some("documentary"),
        "18" => Some("drama"),
        "10751" => Some("family"),
        "14" => Some("fantasy"),
        "36" => Some("history"),
        "27" => Some("horror"),
        "10402" => Some("music"),
        "9648" => Some("mystery"),
        "10749" => Some("romance"),
        "878" => Some("science_fiction"),
        "10770" => Some("tv_movie"),
        "53" => Some("thriller"),
        "10752" => Some("war"),
        "37" => Some("western"),
        "10759" => Some("action_adventure"),
        "10762" => Some("kids"),
        "10763" => Some("news"),
        "10764" => Some("reality"),
        "10765" => Some("sci_fi_fantasy"),
        "10766" => Some("soap"),
        "10767" => Some("talk"),
        "10768" => Some("war_politics"),
        _ => None,
    }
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

/// Resolve one provider genre to its canonical key and canonical English name.
/// Catalog concepts always resolve to their stable key regardless of provider
/// enrichment language; anything outside the catalog becomes an open-tail
/// concept keyed by its normalized name.
pub fn resolve_genre(provider: &str, provider_id: Option<&str>, name: &str) -> ResolvedGenre {
    if provider.eq_ignore_ascii_case("tmdb")
        && let Some(provider_id) = provider_id
        && let Some(key) = tmdb_genre_key(provider_id)
        && let Some(concept) = concept_by_key(key)
    {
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
    let canonical_name = if trimmed.is_empty() {
        "Unknown".to_owned()
    } else {
        trimmed.to_owned()
    };
    ResolvedGenre {
        key: genre_key_from_name(&canonical_name),
        name: canonical_name,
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
    fn tmdb_ids_resolve_independently_of_localized_name() {
        assert_eq!(
            resolve_genre("tmdb", Some("28"), "حركة").key,
            "action",
            "TMDb id 28 is Action even with an Arabic display name"
        );
        assert_eq!(
            resolve_genre("tmdb", Some("53"), "إثارة").key,
            "thriller",
            "Arabic إثارة is TMDb Thriller, not Horror"
        );
        assert_eq!(resolve_genre("tmdb", Some("27"), "Horror").key, "horror");
        assert_eq!(
            resolve_genre("tmdb", Some("10765"), "Sci-Fi & Fantasy").key,
            "sci_fi_fantasy"
        );
    }

    #[test]
    fn names_and_spelling_variants_resolve_cross_provider() {
        assert_eq!(
            resolve_genre("tvdb", Some("120"), "Science-Fiction").key,
            "science_fiction"
        );
        assert_eq!(
            resolve_genre("tvmaze", None, "Science Fiction").key,
            "science_fiction"
        );
        assert_eq!(resolve_genre("tvdb", None, "Sci-Fi").key, "science_fiction");
    }

    #[test]
    fn provider_specific_genres_become_open_tail_concepts() {
        let ext = resolve_genre("tvdb", Some("42"), "Mini-Series");
        assert_eq!(ext.key, "mini_series");
        assert_eq!(ext.name, "Mini-Series");

        let music = resolve_genre("musicbrainz", None, "Shoegaze");
        assert_eq!(music.key, "shoegaze");
        assert_eq!(music.name, "Shoegaze");
    }

    #[test]
    fn concepts_keep_distinct_provider_specific_genres_separate() {
        assert_ne!(
            resolve_genre("tvdb", None, "Suspense").key,
            resolve_genre("tvdb", None, "Thriller").key
        );
        assert_ne!(
            resolve_genre("tvdb", None, "Anime").key,
            resolve_genre("tvdb", None, "Animation").key
        );
    }
}
