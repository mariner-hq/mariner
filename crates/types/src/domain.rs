//! Domain primitives — newtype wrappers that make invalid states unrepresentable.
//!
//! Entity identifiers are never bare integers. Each entity type
//! gets its own newtype so the compiler rejects accidental cross-type mixing
//! (e.g. passing a `GenreId` where a `LibraryId` is expected), and a `Library`
//! id can never be confused with a `Collection` id.
//!
//! Every identifier is a **UUID v7** (RFC 9562), generated application-side
//! and stored as canonical 36-char lowercase-hyphenated TEXT in SQLite.
//! UUID v7 is time-ordered (millisecond timestamp + monotonic counter),
//! which gives B-tree write locality during bulk scanner inserts and makes
//! `ORDER BY id` creation order for free. Callers never rely on the database
//! to mint ids: every INSERT binds an explicit `XxxId::new`.
//!
//! The inner field is **private**: the only construction paths are
//! `XxxId::new` (fresh UUID v7) and `XxxId::parse_str` (validates and
//! canonicalizes any recognised UUID string format to hyphenated lowercase),
//! so a non-UUID value is never representable.
//!
//! The wrappers are `Clone` value types that transparently delegate to SQLite
//! TEXT for sqlx (Type / Encode / Decode), so existing `.bind..)` calls
//! and `#[derive(sqlx::FromRow)]` structs keep working unchanged.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::TypeError;

/// Truncate a string to `max_len` characters, appending "…" if shortened.
///
/// Used by the `id_type!` macro's `parse_str` to bound the size of
/// `InvalidId` error values from oversized path parameters or request
/// bodies.
fn truncate_str(s: &str) -> String {
    const MAX_LEN: usize = 100;
    if s.len() <= MAX_LEN {
        return s.to_owned();
    }
    // Never slice mid-codepoint: walk back to the nearest char boundary.
    let mut end = MAX_LEN;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

macro_rules! id_type {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        ///
        /// This type deliberately has no `Default` impl — see [`new`].
        /// Serde `Deserialize` is derived for internal use (sqlx, domain
        /// events), but it does **not** validate UUID format: request ids
        /// must go through [`parse_str`] / `FromStr` which reject
        /// non-UUID input.
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub struct $name(String);

        // No `Default` impl by design: `XxxId::default` would mint a fresh
        // random UUID on every call, so two "defaults" would silently differ —
        // an easy bug. Callers must use `XxxId::new` explicitly.
        #[allow(clippy::new_without_default)]
        impl $name {
            /// Generate a fresh time-ordered UUID v7 identifier.
            pub fn new() -> Self {
                $name(Uuid::now_v7().to_string())
            }

            /// The canonical UUID string (lowercase hyphenated) — only for
            /// plumbing at DB/boundary edges.
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// Parse and canonicalize a UUID string into this identifier type.
            ///
            /// Accepts any format the `uuid` crate recognises (hyphenated,
            /// simple, `urn:uuid:...`, braced, any case) and canonicalizes to
            /// the standard 36-char lowercase-hyphenated form before storing.
            /// Non-UUID strings are rejected, so a garbage path parameter or
            /// body field can never silently become a (never-matching) id.
            /// The error value is truncated to 100 characters to bound
            /// error messages from oversized inputs.
            pub fn parse_str(value: &str) -> Result<Self, TypeError> {
                let uuid = Uuid::parse_str(value)
                    .map_err(|_| TypeError::InvalidId(truncate_str(value)))?;
                Ok($name(uuid.to_string()))
            }
        }

        impl FromStr for $name {
            type Err = TypeError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::parse_str(s)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        // SQLite TEXT <-> newtype delegation for sqlx.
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
                <String as sqlx::Encode<'q, sqlx::Sqlite>>::encode(self.0, buf)
            }

            fn encode_by_ref(
                &self,
                buf: &mut <sqlx::Sqlite as sqlx::Database>::ArgumentBuffer,
            ) -> Result<sqlx::encode::IsNull, Box<dyn std::error::Error + Send + Sync>> {
                <String as sqlx::Encode<'q, sqlx::Sqlite>>::encode_by_ref(&self.0, buf)
            }
        }

        // Decode trusts the database: every write goes through new or
        // parse_str which guarantee canonical 36-char lowercase-hyphenated
        // UUID v7. A corrupt TEXT value here would produce a silent garbage
        // id. In dev/test builds a `debug_assert!` validates the UUID format;
        // in release we skip the per-row cost because the write paths
        // already enforce correctness. If corruption is suspected, enable
        // debug assertions or run a one-off validation migration.
        #[cfg(feature = "sqlx")]
        impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for $name {
            fn decode(
                value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
            ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
                let raw = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
                debug_assert!(
                    Uuid::parse_str(&raw).is_ok(),
                    "corrupt UUID in database column"
                );
                Ok($name(raw))
            }
        }
    };
}

id_type!(LibraryId, "A library's unique identifier.");
id_type!(ItemId, "A media item's unique identifier.");
id_type!(UserId, "A user's unique identifier.");
id_type!(ProfileId, "A viewer profile's unique identifier.");
id_type!(DeviceId, "A client device's unique identifier.");
id_type!(ScheduledTaskId, "A scheduled task's unique identifier.");
id_type!(TaskRunId, "A scheduled-task run's unique identifier.");
id_type!(JobId, "An on-demand job's unique identifier.");
id_type!(JobRunId, "A job run's unique identifier.");
id_type!(CollectionId, "A collection's unique identifier.");
id_type!(GenreId, "A genre's unique identifier.");
id_type!(CompanyId, "A company's unique identifier.");
id_type!(
    ProviderIdRowId,
    "A provider-id registry row's unique identifier."
);
id_type!(
    ProviderScoreRowId,
    "A provider-score registry row's unique identifier."
);
id_type!(PersonId, "A person's unique identifier.");
id_type!(ShowId, "A TV show's unique identifier.");
id_type!(SeasonId, "A TV season's unique identifier.");
id_type!(ArtistId, "A music artist's unique identifier.");
id_type!(AlbumId, "A music album's unique identifier.");
id_type!(SmartPlaylistId, "A smart playlist's unique identifier.");
id_type!(MediaMetadataId, "A media metadata row's unique identifier.");
id_type!(SessionId, "A session's opaque revocation identifier.");
id_type!(
    MetadataOverrideId,
    "A metadata override row's unique identifier."
);
id_type!(
    CollectionItemId,
    "A collection membership row's unique identifier."
);
id_type!(
    MediaItemGenreId,
    "A media-item/genre join row's unique identifier."
);
id_type!(
    MediaItemCompanyId,
    "A media-item/company join row's unique identifier."
);
id_type!(
    MediaItemCastId,
    "A media-item cast credit row's unique identifier."
);
id_type!(
    MediaItemCrewId,
    "A media-item crew credit row's unique identifier."
);
id_type!(
    MediaTechnicalInfoId,
    "A media technical info row's unique identifier."
);
id_type!(
    TrailerId,
    "A media-item trailer/video link row's unique identifier."
);
id_type!(
    ImageId,
    "A media-item artwork/image variant row's unique identifier."
);
id_type!(
    MediaAudioTrackId,
    "A media audio track row's unique identifier."
);
id_type!(UserFavoriteId, "A user favorite row's unique identifier.");
id_type!(PlaybackStateId, "A playback state row's unique identifier.");
id_type!(SubtitleId, "A subtitle track row's unique identifier.");
id_type!(TrickplayId, "A trickplay data row's unique identifier.");
id_type!(MediaMarkerId, "A media marker row's unique identifier.");
id_type!(DownloadId, "A download record's unique identifier.");
id_type!(BackupId, "A database backup row's unique identifier.");
id_type!(
    ActivityFeedId,
    "An activity-feed entry row's unique identifier."
);
id_type!(
    WebhookConfigId,
    "A webhook configuration row's unique identifier."
);
id_type!(PartyId, "A watch-together party's unique identifier.");
id_type!(
    DuplicateResolutionId,
    "A duplicate-review resolution row's unique identifier."
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_through_string() {
        let id = LibraryId::parse_str("550e8400-e29b-41d4-a716-446655440000").unwrap();
        assert_eq!(id.as_str(), "550e8400-e29b-41d4-a716-446655440000");
        assert_eq!(id.to_string(), "550e8400-e29b-41d4-a716-446655440000");
        assert_eq!(
            LibraryId::from_str("550e8400-e29b-41d4-a716-446655440000").unwrap(),
            id
        );
    }

    #[test]
    fn parse_str_with_oversized_multibyte_input_does_not_panic() {
        // 121 bytes with byte 100 mid-codepoint — the truncated error value
        // must walk back to a char boundary instead of slicing and panicking.
        let giant = format!("a{}", "é".repeat(60));
        assert!(LibraryId::parse_str(&giant).is_err());
    }

    #[test]
    fn parse_str_rejects_non_uuid_strings() {
        assert!(LibraryId::parse_str("not-a-uuid").is_err());
        assert!(LibraryId::parse_str("42").is_err());
        assert!(LibraryId::parse_str("").is_err());
    }

    #[test]
    fn new_generates_distinct_valid_uuid_v7() {
        let a = LibraryId::new();
        let b = LibraryId::new();
        assert_ne!(a, b);
        // Both should be canonical v7 UUIDs (version nibble SortRand = 7).
        for id in [a, b] {
            let u = Uuid::parse_str(id.as_str()).unwrap();
            assert_eq!(u.get_version(), Some(uuid::Version::SortRand));
        }
    }

    #[test]
    fn parse_str_canonicalizes_non_hyphenated_forms() {
        // simple (32-char no hyphen)
        let a = LibraryId::parse_str("550e8400e29b41d4a716446655440000")
            .expect("simple form should be accepted");
        assert_eq!(a.as_str(), "550e8400-e29b-41d4-a716-446655440000");

        // urn:uuid:...
        let b = LibraryId::parse_str("urn:uuid:550e8400-e29b-41d4-a716-446655440000")
            .expect("urn form should be accepted");
        assert_eq!(b.as_str(), "550e8400-e29b-41d4-a716-446655440000");

        // braced
        let c = LibraryId::parse_str("{550e8400-e29b-41d4-a716-446655440000}")
            .expect("braced form should be accepted");
        assert_eq!(c.as_str(), "550e8400-e29b-41d4-a716-446655440000");

        // All three canonicalize to the same string.
        assert_eq!(a, b);
        assert_eq!(a, c);
    }

    #[test]
    fn distinct_id_types_are_not_assignable() {
        // Compile-time property: this only checks that conversion is explicit.
        let lib = LibraryId::new();
        let item = ItemId::new();
        assert_ne!(lib.as_str(), item.as_str());
        // There is intentionally no `From<LibraryId> for ItemId`.
    }
}
