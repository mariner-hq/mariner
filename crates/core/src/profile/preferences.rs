//! Profile-preference registry: the keys a profile may store, their types,
//! defaults, and validation — the single source of truth for what may persist.

use serde_json::Value;
use thiserror::Error;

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
    OneOf(&'static [&'static str]),
}

impl PreferenceKind {
    /// The transported token, shared with the settings UI vocabulary.
    pub fn as_str(self) -> &'static str {
        match self {
            PreferenceKind::Bool => "bool",
            PreferenceKind::Percent => "percent",
            PreferenceKind::IntRange { .. } => "int",
            PreferenceKind::Language => "language",
            PreferenceKind::OneOf(_) => "oneof",
        }
    }

    /// The `OneOf` tokens, exposed so client option lists cannot drift from the registry.
    pub fn options(self) -> &'static [&'static str] {
        match self {
            PreferenceKind::OneOf(tokens) => tokens,
            _ => &[],
        }
    }

    /// Inclusive bounds for an `IntRange`, exposed so range controls never hardcode limits.
    pub fn bounds(self) -> Option<(i64, i64)> {
        match self {
            PreferenceKind::IntRange { min, max } => Some((min, max)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferenceSection {
    Interface,
    Playback,
    Subtitles,
    Accessibility,
    Discovery,
    /// Product/onboarding state the viewer does not tune directly.
    Onboarding,
}

impl PreferenceSection {
    pub fn as_str(self) -> &'static str {
        match self {
            PreferenceSection::Interface => "interface",
            PreferenceSection::Playback => "playback",
            PreferenceSection::Subtitles => "subtitles",
            PreferenceSection::Accessibility => "accessibility",
            PreferenceSection::Discovery => "discovery",
            PreferenceSection::Onboarding => "onboarding",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreferenceDef {
    pub key: &'static str,
    pub kind: PreferenceKind,
    /// JSON literal; parsed by [`default_value`] and validated by a registry test.
    pub default_json: &'static str,
    pub section: PreferenceSection,
    /// Stored and transported but never rendered as a control: product state, not viewer tuning.
    pub hidden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferenceSource {
    Default,
    Profile,
}

/// Key for the home discovery ordering; consumers read it by this constant so it has one owner.
pub const HOME_ORDERING_KEY: &str = "home.ordering";

/// Per-profile interface language override; `""` means match the device/default.
pub const UI_LANGUAGE_KEY: &str = "interface.language";
pub const PREFERRED_AUDIO_LANGUAGE_KEY: &str = "playback.preferred_audio_language";

/// Deprecated v0.5 profile flag. Installation setup is exclusively admin-owned.
pub const SETUP_COMPLETION_KEY: &str = "onboarding.setup_completed";

// One literal supplies both the registry's JSON and the typed playback default.
macro_rules! playback_percent {
    ($def:ident, $key:literal, $min:literal..=$max:literal, $default:ident = $value:literal) => {
        pub(crate) const $default: u8 = $value;
        pub const $def: PreferenceDef = PreferenceDef {
            key: $key,
            kind: PreferenceKind::IntRange {
                min: $min,
                max: $max,
            },
            default_json: stringify!($value),
            section: PreferenceSection::Playback,
            hidden: false,
        };
    };
}

// Disjoint ranges guarantee a valid pair even when only one key is reset.
playback_percent!(
    SAVE_PERCENT,
    "playback.save_percent",
    0..=25,
    DEFAULT_MINIMUM = 5
);
playback_percent!(
    COMPLETION_PERCENT,
    "playback.completion_percent",
    75..=99,
    DEFAULT_COMPLETION = 95
);

/// Every preference a profile may store. Order drives UI rendering.
pub static PROFILE_PREFERENCES: &[PreferenceDef] = &[
    PreferenceDef {
        key: UI_LANGUAGE_KEY,
        kind: PreferenceKind::Language,
        default_json: "\"\"",
        section: PreferenceSection::Interface,
        hidden: false,
    },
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
    SAVE_PERCENT,
    COMPLETION_PERCENT,
    PreferenceDef {
        key: PREFERRED_AUDIO_LANGUAGE_KEY,
        kind: PreferenceKind::Language,
        default_json: "\"\"",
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
        key: SETUP_COMPLETION_KEY,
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

pub fn find_preference_def(key: &str) -> Option<&'static PreferenceDef> {
    PROFILE_PREFERENCES.iter().find(|def| def.key == key)
}

/// The registry default, or `Null` for a malformed literal (a registry test forbids that).
pub fn default_value(def: &PreferenceDef) -> Value {
    serde_json::from_str(def.default_json).unwrap_or(Value::Null)
}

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

#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PreferenceError {
    #[error("unknown preference key: {0}")]
    UnknownKey(String),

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
    fn tour_completion_is_hidden_and_defaults_off() {
        let def = find_preference_def("onboarding.tour_completed").unwrap();
        assert!(def.hidden);
        assert_eq!(default_value(def), json!(false));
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

        let ui_language = find_preference_def(UI_LANGUAGE_KEY).unwrap();
        assert_eq!(ui_language.kind, PreferenceKind::Language);
        assert_eq!(ui_language.section, PreferenceSection::Interface);
        assert_eq!(ui_language.default_json, "\"\"");
        assert!(validate_preference(ui_language, &json!("")).is_ok());
        assert!(validate_preference(ui_language, &json!("ar")).is_ok());
        assert!(validate_preference(ui_language, &json!("AR")).is_err());

        let one_of = find_preference_def("playback.resume_behaviour").unwrap();
        assert!(validate_preference(one_of, &json!("ask")).is_ok());
        assert!(validate_preference(one_of, &json!("nope")).is_err());

        let on_finish = find_preference_def("playback.on_finish").unwrap();
        assert!(validate_preference(on_finish, &json!("home")).is_ok());
        assert!(validate_preference(on_finish, &json!("details")).is_ok());
        assert!(validate_preference(on_finish, &json!("nope")).is_err());
    }
}
