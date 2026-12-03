//! On-demand job vocabulary for the queue and its durable run history. The
//! recurring scheduler and the on-demand queue share this catalog, so these
//! enums are the persisted/interchange vocabulary and the only place a token is
//! spelled out.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Declare a string-backed enum whose SQL/JSON token is explicit. Each token is
/// spelled once and used by [`as_str`], the SQLite bridge and serde, so stored
/// and serialized values cannot drift; unknown stored tokens are rejected rather
/// than silently coerced.
macro_rules! str_enum {
    (
        $(#[$meta:meta])*
        $name:ident {
            $($variant:ident => $text:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $(
                #[serde(rename = $text)]
                $variant,
            )+
        }

        impl $name {
            /// The SQL/JSON token for this value.
            pub const fn as_str(&self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            /// Parse a stored or wire token; unknown values are rejected.
            pub fn parse(value: &str) -> Option<Self> {
                match value {
                    $($text => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        #[cfg(feature = "sqlx")]
        impl sqlx::Type<sqlx::Sqlite> for $name {
            fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
                <String as sqlx::Type<sqlx::Sqlite>>::type_info()
            }
        }

        #[cfg(feature = "sqlx")]
        impl<'q> sqlx::Encode<'q, sqlx::Sqlite> for $name {
            fn encode(
                self,
                buf: &mut <sqlx::Sqlite as sqlx::Database>::ArgumentBuffer,
            ) -> Result<sqlx::encode::IsNull, Box<dyn std::error::Error + Send + Sync>> {
                <&str as sqlx::Encode<'q, sqlx::Sqlite>>::encode(self.as_str(), buf)
            }

            fn encode_by_ref(
                &self,
                buf: &mut <sqlx::Sqlite as sqlx::Database>::ArgumentBuffer,
            ) -> Result<sqlx::encode::IsNull, Box<dyn std::error::Error + Send + Sync>> {
                <&str as sqlx::Encode<'q, sqlx::Sqlite>>::encode_by_ref(&self.as_str(), buf)
            }
        }

        #[cfg(feature = "sqlx")]
        impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for $name {
            fn decode(
                value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
            ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
                let raw = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
                Self::parse(&raw).ok_or_else(|| {
                    format!("unknown {} value in database: {raw}", stringify!($name)).into()
                })
            }
        }
    };
}

str_enum!(
    /// Lifecycle state of one on-demand job. `queued` and `running` are the only
    /// active states; the dedupe index and the dispatcher's claim scope to them.
    JobStatus {
        Queued => "queued",
        Running => "running",
        Succeeded => "succeeded",
        Failed => "failed",
        Cancelled => "cancelled",
    }
);

impl JobStatus {
    /// Whether no further transition is possible without an explicit retry.
    pub const fn is_terminal(&self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    /// Whether a worker may hold or claim this job.
    pub const fn is_active(&self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

str_enum!(
    /// Unit of a job's progress counters. `us` is microseconds of media processed
    /// (ffmpeg's `out_time`, reported against the probed duration), letting the
    /// UI derive a percentage and ETA without server-side formatting.
    ProgressUnit {
        Microseconds => "us",
        Bytes => "bytes",
        Items => "items",
        Percent => "percent",
    }
);

str_enum!(
    /// Why a `queued` job is deliberately not claimed yet. Orthogonal to
    /// [`JobStatus`]: a parked job holds no worker slot and is still `queued`.
    WaitingReason {
        PlaybackActive => "playback_active",
    }
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_round_trip_through_parse() {
        for status in [
            JobStatus::Queued,
            JobStatus::Running,
            JobStatus::Succeeded,
            JobStatus::Failed,
            JobStatus::Cancelled,
        ] {
            assert_eq!(JobStatus::parse(status.as_str()), Some(status));
            assert_eq!(status.to_string(), status.as_str());
        }
        for unit in [
            ProgressUnit::Microseconds,
            ProgressUnit::Bytes,
            ProgressUnit::Items,
            ProgressUnit::Percent,
        ] {
            assert_eq!(ProgressUnit::parse(unit.as_str()), Some(unit));
        }
        assert_eq!(
            WaitingReason::parse(WaitingReason::PlaybackActive.as_str()),
            Some(WaitingReason::PlaybackActive)
        );
    }

    #[test]
    fn tokens_are_example_title_and_sql_spelling() {
        assert_eq!(JobStatus::Queued.as_str(), "queued");
        assert_eq!(ProgressUnit::Microseconds.as_str(), "us");
        assert_eq!(WaitingReason::PlaybackActive.as_str(), "playback_active");
        // Serde uses the same token as the database.
        let json = serde_json::to_string(&WaitingReason::PlaybackActive).expect("serialize");
        assert_eq!(json, "\"playback_active\"");
    }

    #[test]
    fn unknown_tokens_are_rejected() {
        assert_eq!(JobStatus::parse("PENDING"), None);
        assert_eq!(ProgressUnit::parse("frames"), None);
        assert_eq!(WaitingReason::parse(""), None);
    }

    #[test]
    fn terminal_and_active_partition_the_statuses() {
        assert!(JobStatus::Queued.is_active());
        assert!(JobStatus::Running.is_active());
        assert!(!JobStatus::Queued.is_terminal());
        for status in [
            JobStatus::Succeeded,
            JobStatus::Failed,
            JobStatus::Cancelled,
        ] {
            assert!(status.is_terminal());
            assert!(!status.is_active());
        }
    }
}
