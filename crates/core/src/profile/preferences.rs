//! Profile-preference registry: the keys a profile may store, their types,
//! their defaults, and their validation. Mirrors the editable-setting registry
//! in `config.rs` — the registry is the single source of truth for what a
//! profile may persist, so no unknown key is ever silently accepted.

use serde_json::Value;
use thiserror::Error;

/// The JSON value type a preference accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferenceKind {
    Bool,
    /// Integer 0–100.
    Percent,
    /// Integer within an inclusive range (e.g. a duration in seconds).
    IntRange {
        min: i64,
        max: i64,
    },
    /// Lowercase ISO 639 primary subtag, or `""` for no preference.
    Language,
    /// One of a fixed token set.
    OneOf(&'static [&'static str]),
}

impl PreferenceKind {
    /// The transported token, shared with the settings UI's kind vocabulary.
    pub fn as_str(self) -> &'static str {
        match self {
            PreferenceKind::Bool => "bool",
            PreferenceKind::Percent => "percent",
            PreferenceKind::IntRange { .. } => "int",
            PreferenceKind::Language => "language",
            PreferenceKind::OneOf(_) => "oneof",
        }
    }

    /// The allowed tokens for a `OneOf` preference, exposed to clients so the
    /// option list can never drift from the registry. Empty for other kinds.
    pub fn options(self) -> &'static [&'static str] {
        match self {
            PreferenceKind::OneOf(tokens) => tokens,
            _ => &[],
        }
    }

    /// The inclusive bounds for an [`PreferenceKind::IntRange`] preference,
    /// exposed to clients so a range control never hardcodes the limits.
    /// `None` for other kinds.
    pub fn bounds(self) -> Option<(i64, i64)> {
        match self {
            PreferenceKind::IntRange { min, max } => Some((min, max)),
            _ => None,
        }
    }
}

/// Which card a preference is rendered under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferenceSection {
    Playback,
    Subtitles,
    Accessibility,
    Discovery,
    /// Product/onboarding state the viewer does not tune directly.
    Onboarding,
}

impl PreferenceSection {
    /// The transported section token.
    pub fn as_str(self) -> &'static str {
        match self {
            PreferenceSection::Playback => "playback",
            PreferenceSection::Subtitles => "subtitles",
            PreferenceSection::Accessibility => "accessibility",
            PreferenceSection::Discovery => "discovery",
            PreferenceSection::Onboarding => "onboarding",
        }
    }
}

/// One profile preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreferenceDef {
    pub key: &'static str,
    pub kind: PreferenceKind,
    /// JSON literal; parsed by [`default_value`] and validated by a registry test.
    pub default_json: &'static str,
    pub section: PreferenceSection,
    /// Hidden preferences are still stored, validated, and transported (their
    /// value is readable by the client), but the settings UI must never render
    /// them as a control. They carry product state, not viewer-facing tuning.
    pub hidden: bool,
}

/// Where a preference's effective value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferenceSource {
    Default,
    Profile,
}

/// The profile preference key that selects the home discovery ordering.
/// Consumers read it by this constant so the key has one owner.
pub const HOME_ORDERING_KEY: &str = "home.ordering";

/// Every preference a profile may store. Order drives UI rendering.
pub static PROFILE_PREFERENCES: &[PreferenceDef] = &[
    PreferenceDef {
        key: "playback.autoplay_next",
        kind: PreferenceKind::Bool,
        default_json: "true",
        section: PreferenceSection::Playback,
        hidden: false,
    },
    PreferenceDef {
        key: "playback.next_up_wait",
        kind: PreferenceKind::IntRange { min: 0, max: 30 },
        default_json: "10",
        section: PreferenceSection::Playback,
        hidden: false,
    },
    PreferenceDef {
        key: "playback.on_finish",
        kind: PreferenceKind::OneOf(&["stay", "home", "details"]),
        default_json: "\"stay\"",
        section: PreferenceSection::Playback,
        hidden: false,
    },
    PreferenceDef {
        key: "playback.resume_behaviour",
        kind: PreferenceKind::OneOf(&["ask", "resume", "restart"]),
        default_json: "\"ask\"",
        section: PreferenceSection::Playback,
        hidden: false,
    },
    PreferenceDef {
        key: "playback.default_volume",
        kind: PreferenceKind::Percent,
        default_json: "70",
        section: PreferenceSection::Playback,
        hidden: false,
    },
    PreferenceDef {
        key: "subtitles.default_mode",
        kind: PreferenceKind::OneOf(&["off", "always", "foreign_audio"]),
        default_json: "\"always\"",
        section: PreferenceSection::Subtitles,
        hidden: false,
    },
    PreferenceDef {
        key: "subtitles.preferred_language",
        kind: PreferenceKind::Language,
        default_json: "\"\"",
        section: PreferenceSection::Subtitles,
        hidden: false,
    },
    PreferenceDef {
        key: "subtitles.prefer_forced",
        kind: PreferenceKind::Bool,
        default_json: "false",
        section: PreferenceSection::Subtitles,
        hidden: false,
    },
    PreferenceDef {
        key: "onboarding.tour_completed",
        kind: PreferenceKind::Bool,
        default_json: "false",
        section: PreferenceSection::Onboarding,
        hidden: true,
    },
    PreferenceDef {
        key: HOME_ORDERING_KEY,
        kind: PreferenceKind::OneOf(&["smart", "recent"]),
        default_json: "\"smart\"",
        section: PreferenceSection::Discovery,
        hidden: false,
    },
];

/// Look up a registered preference by key.
pub fn find_preference_def(key: &str) -> Option<&'static PreferenceDef> {
    PROFILE_PREFERENCES.iter().find(|def| def.key == key)
}

/// The registry default for a preference. A malformed literal yields `Null`;
/// a registry test guarantees that cannot happen for a shipped definition.
pub fn default_value(def: &PreferenceDef) -> Value {
    serde_json::from_str(def.default_json).unwrap_or(Value::Null)
}

/// Validate a value against its preference definition.
pub fn validate_preference(def: &PreferenceDef, value: &Value) -> Result<(), PreferenceError> {
    let invalid = |detail: &str| PreferenceError::InvalidValue {
        key: def.key.to_owned(),
        detail: detail.to_owned(),
    };
    match def.kind {
        PreferenceKind::Bool => {
            if value.is_boolean() {
                Ok(())
            } else {
                Err(invalid("expected true or false"))
            }
        }
        PreferenceKind::Percent => match value.as_i64() {
            Some(n) if (0..=100).contains(&n) => Ok(()),
            _ => Err(invalid("expected an integer between 0 and 100")),
        },
        PreferenceKind::IntRange { min, max } => match value.as_i64() {
            Some(n) if (min..=max).contains(&n) => Ok(()),
            _ => Err(invalid(&format!(
                "expected an integer between {min} and {max}"
            ))),
        },
        PreferenceKind::Language => {
            let s = value
                .as_str()
                .ok_or_else(|| invalid("expected a language code"))?;
            let shaped = s.is_empty()
                || ((2..=3).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase()));
            if shaped {
                Ok(())
            } else {
                Err(invalid(
                    "expected a lowercase 2-3 letter language code, or \"\"",
                ))
            }
        }
        PreferenceKind::OneOf(allowed) => {
            let s = value
                .as_str()
                .ok_or_else(|| invalid("expected one of the allowed tokens"))?;
            if allowed.contains(&s) {
                Ok(())
            } else {
                Err(invalid(&format!("expected one of: {}", allowed.join(", "))))
            }
        }
    }
}

/// Errors from preference registry lookup and validation.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PreferenceError {
    /// The key is not in [`PROFILE_PREFERENCES`].
    #[error("unknown preference key: {0}")]
    UnknownKey(String),

    /// The value failed the preference's type or range validation.
    #[error("invalid value for {key}: {detail}")]
    InvalidValue { key: String, detail: String },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashSet;

    #[test]
    fn every_default_parses_and_validates() {
        for def in PROFILE_PREFERENCES {
            let value = default_value(def);
            assert_ne!(value, Value::Null, "{} default must parse", def.key);
            validate_preference(def, &value)
                .unwrap_or_else(|e| panic!("{} default must validate: {e}", def.key));
        }
    }

    #[test]
    fn keys_are_unique_and_dotted() {
        let mut seen = HashSet::new();
        for def in PROFILE_PREFERENCES {
            assert!(def.key.contains('.'), "{} must be a dotted key", def.key);
            assert!(
                seen.insert(def.key),
                "duplicate preference key: {}",
                def.key
            );
            assert_eq!(
                find_preference_def(def.key).map(|d| d.key),
                Some(def.key),
                "{} must resolve through the registry lookup",
                def.key
            );
        }
    }

    #[test]
    fn hidden_tour_preference_is_flagged_and_defaults_off() {
        let def = find_preference_def("onboarding.tour_completed").unwrap();
        assert!(
            def.hidden,
            "the tour preference must not render as a setting"
        );
        assert_eq!(default_value(def), json!(false));
        assert!(
            PROFILE_PREFERENCES
                .iter()
                .filter(|d| !d.hidden)
                .all(|d| d.key != "onboarding.tour_completed")
        );
    }

    #[test]
    fn validation_rejects_out_of_range_and_wrong_types() {
        let bool_def = find_preference_def("playback.autoplay_next").unwrap();
        assert!(validate_preference(bool_def, &json!(true)).is_ok());
        assert!(validate_preference(bool_def, &json!("yes")).is_err());

        let percent = find_preference_def("playback.default_volume").unwrap();
        assert!(validate_preference(percent, &json!(0)).is_ok());
        assert!(validate_preference(percent, &json!(100)).is_ok());
        assert!(validate_preference(percent, &json!(101)).is_err());
        assert!(validate_preference(percent, &json!(-1)).is_err());
        assert!(validate_preference(percent, &json!(70.5)).is_err());

        let int_range = find_preference_def("playback.next_up_wait").unwrap();
        assert!(validate_preference(int_range, &json!(0)).is_ok());
        assert!(validate_preference(int_range, &json!(30)).is_ok());
        assert!(validate_preference(int_range, &json!(10)).is_ok());
        assert!(validate_preference(int_range, &json!(31)).is_err());
        assert!(validate_preference(int_range, &json!(-1)).is_err());
        assert!(validate_preference(int_range, &json!(1.5)).is_err());
        assert_eq!(int_range.kind.bounds(), Some((0, 30)));

        let language = find_preference_def("subtitles.preferred_language").unwrap();
        assert!(validate_preference(language, &json!("")).is_ok());
        assert!(validate_preference(language, &json!("en")).is_ok());
        assert!(validate_preference(language, &json!("fre")).is_ok());
        assert!(validate_preference(language, &json!("EN")).is_err());
        assert!(validate_preference(language, &json!("english")).is_err());

        let one_of = find_preference_def("playback.resume_behaviour").unwrap();
        assert!(validate_preference(one_of, &json!("ask")).is_ok());
        assert!(validate_preference(one_of, &json!("nope")).is_err());

        let on_finish = find_preference_def("playback.on_finish").unwrap();
        assert!(validate_preference(on_finish, &json!("home")).is_ok());
        assert!(validate_preference(on_finish, &json!("details")).is_ok());
        assert!(validate_preference(on_finish, &json!("nope")).is_err());
    }
}
