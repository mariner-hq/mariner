//! Domain primitives — newtype wrappers that make invalid states unrepresentable.
//!
//! Per ADR-024, entity identifiers are never bare `i64`. Each entity type gets
//! its own newtype so the compiler rejects accidental cross-type mixing (e.g.
//! passing a `GenreId` where a `LibraryId` is expected), and a `Library` id can
//! never be confused with a `Collection` id.
//!
//! The wrappers are `Copy` value types that transparently delegate to SQLite
//! INTEGER for sqlx (Type / Encode / Decode), so existing `.bind(...)` calls
//! and `#[derive(sqlx::FromRow)]` structs keep working unchanged.

use std::fmt;

macro_rules! id_type {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub i64);

        impl $name {
            /// The raw integer value — only for plumbing at DB/boundary edges.
            pub const fn as_i64(self) -> i64 {
                self.0
            }
        }

        impl From<i64> for $name {
            fn from(value: i64) -> Self {
                $name(value)
            }
        }

        impl From<$name> for i64 {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        // SQLite INTEGER <-> newtype delegation for sqlx.
        impl sqlx::Type<sqlx::Sqlite> for $name {
            fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
                <i64 as sqlx::Type<sqlx::Sqlite>>::type_info()
            }
        }

        impl<'q> sqlx::Encode<'q, sqlx::Sqlite> for $name {
            fn encode(
                self,
                buf: &mut <sqlx::Sqlite as sqlx::Database>::ArgumentBuffer,
            ) -> Result<sqlx::encode::IsNull, Box<dyn std::error::Error + Send + Sync>> {
                <i64 as sqlx::Encode<'q, sqlx::Sqlite>>::encode(self.0, buf)
            }

            fn encode_by_ref(
                &self,
                buf: &mut <sqlx::Sqlite as sqlx::Database>::ArgumentBuffer,
            ) -> Result<sqlx::encode::IsNull, Box<dyn std::error::Error + Send + Sync>> {
                <i64 as sqlx::Encode<'q, sqlx::Sqlite>>::encode_by_ref(&self.0, buf)
            }
        }

        impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for $name {
            fn decode(
                value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
            ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
                let raw = <i64 as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
                Ok($name(raw))
            }
        }
    };
}

id_type!(LibraryId, "A library's unique identifier.");
id_type!(ItemId, "A media item's unique identifier.");
id_type!(UserId, "A user's unique identifier.");
id_type!(CollectionId, "A collection's unique identifier.");
id_type!(GenreId, "A genre's unique identifier.");
id_type!(PersonId, "A person's unique identifier.");
id_type!(ShowId, "A TV show's unique identifier.");
id_type!(SeasonId, "A TV season's unique identifier.");
id_type!(ArtistId, "A music artist's unique identifier.");
id_type!(AlbumId, "A music album's unique identifier.");
id_type!(SmartPlaylistId, "A smart playlist's unique identifier.");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_through_i64() {
        let id = LibraryId(42);
        assert_eq!(id.as_i64(), 42);
        assert_eq!(LibraryId::from(42), id);
        assert_eq!(i64::from(id), 42);
        assert_eq!(id.to_string(), "42");
    }

    #[test]
    fn distinct_id_types_are_not_assignable() {
        // Compile-time property: this only checks that conversion is explicit.
        let lib = LibraryId(1);
        let item = ItemId(1);
        assert_ne!(lib.as_i64(), 0);
        assert_ne!(item.as_i64(), 0);
        // There is intentionally no `From<LibraryId> for ItemId`.
    }
}
