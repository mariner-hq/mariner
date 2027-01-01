//! Plain shared data for the workspace: entity identifiers, shared enums, the
//! content-rating vocabulary and persisted/interchange structs. No I/O and no
//! logic beyond constructors that enforce an invariant; the `sqlx` feature adds
//! the SQLite conversions.

#![cfg_attr(test, allow(clippy::panic))]
use thiserror::Error;

pub mod content_restriction;
mod domain;
mod enums;
pub mod event_names;
pub mod genre_catalog;
pub mod helpers;
mod iso_codes;
pub mod jobs;
pub mod language;
pub mod markers;
pub mod naming;
mod normalize;
mod page;
pub use page::{Page, PageInfo, PageWindow};
pub mod probe;
pub mod providers;
pub mod subtitle;
pub mod theme;
pub mod theme_contract;
pub mod transliterate;

pub use content_restriction::ContentRestriction;
pub use domain::*;
pub use enums::{
    DetectionMethod, LibraryType, MarkerKind, MarkerSource, ProfileError, ProfileKind,
};
pub use event_names::{DomainEventName, PartyEventName, PresenceEventName};
pub use genre_catalog::{
    GENRE_CONCEPTS, GenreConcept, ResolvedGenre, canonical_key_for_name, concept_by_key,
    normalize_genre_name, open_tail_genre_key, resolve_genre,
};
pub use helpers::{iso_date_to_epoch, truncate_chars};
pub use jobs::{JobStatus, ProgressUnit, WaitingReason};
pub use language::{
    SUPPORTED_METADATA_LANGUAGES, country_supported_language, is_supported_metadata_language,
    language_aliases, normalize_language,
};
pub use markers::{BlackRun, START_REFINE_BACK, START_REFINE_GAP, refine_run_start};
pub use naming::ParsedFilename;
pub use normalize::normalize_name;
pub use probe::{
    PROBE_VERSION, ProbedAudioTrack, ProbedChapter, ProbedSubtitleTrack, ProbedTechnicalInfo,
    classify_chapter, is_hdr_transfer, is_high_bit_depth_pix_fmt, is_hlg_transfer, is_pq_transfer,
};
pub use theme::*;
pub use theme_contract::{ThemeContract, ThemeLimits, contract, default_theme_id};
pub use transliterate::{has_non_latin_script, romanize, romanize_checked};

/// Errors raised while parsing or validating shared data types.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum TypeError {
    /// Truncated to 100 characters so error messages from request bodies stay
    /// bounded.
    #[error("not a valid UUID identifier: {0}")]
    InvalidId(String),

    #[error("invalid library type: {0}")]
    InvalidLibraryType(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_error_display_is_stable() {
        assert_eq!(
            TypeError::InvalidId("abc".into()).to_string(),
            "not a valid UUID identifier: abc"
        );
        assert_eq!(
            TypeError::InvalidLibraryType("bad".into()).to_string(),
            "invalid library type: bad"
        );
    }
}
