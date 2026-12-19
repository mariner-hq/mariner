//! Opaque bearer-token hashing.
//!
//! Raw tokens are high-entropy UUID v4 values generated at the service
//! boundary. Only the deterministic SHA-256 hash is persisted; equality lookup
//! hashes the presented token before querying SQLite.

use sha2::{Digest, Sha256};
use std::fmt;

/// A persisted, one-way hash of an opaque bearer token.
///
/// The versioned prefix keeps the stored format self-describing and leaves room
/// for a future algorithm change without guessing at raw legacy rows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TokenHash(String);

impl TokenHash {
    /// Hash a raw token for storage or equality lookup.
    pub fn from_raw(raw: &str) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let digest = Sha256::digest(raw.as_bytes());
        let mut hex = String::with_capacity(7 + digest.len() * 2);
        hex.push_str("sha256:");
        for byte in digest {
            hex.push(HEX[(byte >> 4) as usize] as char);
            hex.push(HEX[(byte & 0x0f) as usize] as char);
        }
        Self(hex)
    }

    /// Parse a stored hash value, rejecting anything outside the current format.
    pub fn parse_stored(value: impl Into<String>) -> Result<Self, String> {
        let value = value.into();
        let Some(hex) = value.strip_prefix("sha256:") else {
            return Err("stored token hash is missing the sha256: prefix".to_owned());
        };
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("stored token hash is not 64 hex characters".to_owned());
        }
        Ok(Self(value))
    }

    /// The versioned lowercase hex representation persisted in SQLite.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TokenHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl sqlx::Type<sqlx::Sqlite> for TokenHash {
    fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
        <String as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
}

impl<'q> sqlx::Encode<'q, sqlx::Sqlite> for TokenHash {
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

impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for TokenHash {
    fn decode(
        value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
        let raw = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
        Self::parse_stored(raw).map_err(|e| e.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_deterministic_versioned_and_prefixed() {
        let first = TokenHash::from_raw("token-value");
        let second = TokenHash::from_raw("token-value");
        assert_eq!(first, second);
        assert!(first.as_str().starts_with("sha256:"));
        assert_eq!(first.as_str().len(), 7 + 64);
        assert_ne!(first, TokenHash::from_raw("other-token"));
    }

    #[test]
    fn parse_stored_rejects_raw_or_malformed_values() {
        assert!(TokenHash::parse_stored("token-value").is_err());
        assert!(TokenHash::parse_stored("sha256:nothex").is_err());
        let hash = TokenHash::from_raw("token-value");
        assert_eq!(
            TokenHash::parse_stored(hash.as_str()).expect("valid stored hash"),
            hash
        );
    }
}
