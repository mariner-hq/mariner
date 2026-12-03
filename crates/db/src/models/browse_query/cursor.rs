//! Opaque keyset cursor. A page is ordered by `(sort value, result_kind,
//! result_id)`, a total order, so the next page seeks strictly past the last
//! row without repeating or skipping. The token records the sort list it was
//! minted for, so a replay against a different order is rejected.

use crate::models::error::ModelError;
use crate::models::media_item::ResultKind;
use crate::{ItemId, ShowId};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteValueRef;
use sqlx::{Sqlite, TypeInfo, ValueRef};

/// Bumped when the token shape changes; older tokens are rejected, not misread.
const CURSOR_VERSION: u8 = 1;

/// Bound on an inbound token so a claimed cursor cannot smuggle an unbounded
/// string into a SQL bind.
const MAX_CURSOR_TOKEN_LEN: usize = 8 * 1024;

/// One typed SQLite sort value — the cursor's half of the
/// `(sort value, result_kind, result_id)` tuple.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum CursorValue {
    Text(String),
    Integer(i64),
    Real(f64),
}

/// The last row of a page — where the next page starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrowseCursor {
    v: u8,
    sort: String,
    /// The row's primary sort value; `None` is SQL NULL (NULLs sort last).
    value: Option<CursorValue>,
    kind: ResultKind,
    id: String,
}

impl BrowseCursor {
    /// Build a cursor from the last row of a page; `sort` is the canonical sort
    /// list the page was ordered by.
    pub fn new(
        sort: impl Into<String>,
        value: Option<CursorValue>,
        kind: ResultKind,
        id: impl Into<String>,
    ) -> Self {
        Self {
            v: CURSOR_VERSION,
            sort: sort.into(),
            value,
            kind,
            id: id.into(),
        }
    }

    pub fn sort(&self) -> &str {
        &self.sort
    }

    pub fn value(&self) -> Option<&CursorValue> {
        self.value.as_ref()
    }

    pub fn kind(&self) -> ResultKind {
        self.kind
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Serialize to the opaque token a response carries as `next_cursor`.
    pub fn encode(&self) -> Result<String, ModelError> {
        serde_json::to_string(self)
            .map_err(|e| ModelError::DatabaseError(format!("failed to encode browse cursor: {e}")))
    }

    /// Parse and validate a client-supplied token. Every malformed shape is
    /// [`ModelError::InvalidModel`] (API 422), never a silently different page.
    pub fn decode(token: &str) -> Result<Self, ModelError> {
        if token.len() > MAX_CURSOR_TOKEN_LEN {
            return Err(ModelError::InvalidModel("cursor is too long"));
        }
        let mut cursor: Self = serde_json::from_str(token)
            .map_err(|_| ModelError::InvalidModel("cursor is not a valid browse cursor"))?;
        if cursor.v != CURSOR_VERSION {
            return Err(ModelError::InvalidModel(
                "cursor was issued by an unsupported version",
            ));
        }
        if cursor.sort.is_empty() {
            return Err(ModelError::InvalidModel("cursor is missing its sort order"));
        }
        // UUID comparisons are case-sensitive in SQLite, so an uppercase id
        // must be rewritten to the stored lowercase form or the seek matches
        // nothing.
        cursor.id = match cursor.kind {
            ResultKind::Item => ItemId::parse_str(&cursor.id)
                .map_err(|_| ModelError::InvalidModel("cursor has an invalid item id"))?
                .to_string(),
            ResultKind::Show => ShowId::parse_str(&cursor.id)
                .map_err(|_| ModelError::InvalidModel("cursor has an invalid show id"))?
                .to_string(),
        };
        Ok(cursor)
    }

    /// Reject a cursor whose value cannot belong to `field`'s sort expression;
    /// binding a mismatch would return an arbitrary slice of the list.
    pub fn validate_for(&self, field: super::model::SortField) -> Result<(), ModelError> {
        match (&self.value, field.is_non_nullable()) {
            (None, true) => {
                return Err(ModelError::InvalidModel(
                    "cursor value is null for a non-nullable sort",
                ));
            }
            (Some(CursorValue::Text(_)), _) if field.is_numeric() => {
                return Err(ModelError::InvalidModel(
                    "cursor value type does not match the sort field",
                ));
            }
            (Some(CursorValue::Integer(_) | CursorValue::Real(_)), _) if !field.is_numeric() => {
                return Err(ModelError::InvalidModel(
                    "cursor value type does not match the sort field",
                ));
            }
            _ => {}
        }
        Ok(())
    }
}

/// Cursor rows select the raw SQLite value type, so decoding is dynamic —
/// `compatible` accepts every type because the concrete one is decided per row.
impl sqlx::Type<Sqlite> for CursorValue {
    fn type_info() -> <Sqlite as sqlx::Database>::TypeInfo {
        <String as sqlx::Type<Sqlite>>::type_info()
    }

    fn compatible(_: &<Sqlite as sqlx::Database>::TypeInfo) -> bool {
        true
    }
}

impl<'r> sqlx::Decode<'r, Sqlite> for CursorValue {
    fn decode(
        value: SqliteValueRef<'r>,
    ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
        match value.type_info().name() {
            "INTEGER" => Ok(CursorValue::Integer(
                <i64 as sqlx::Decode<'r, Sqlite>>::decode(value)?,
            )),
            "REAL" | "FLOAT" | "DOUBLE" => Ok(CursorValue::Real(<f64 as sqlx::Decode<
                'r,
                Sqlite,
            >>::decode(value)?)),
            "TEXT" => Ok(CursorValue::Text(
                <String as sqlx::Decode<'r, Sqlite>>::decode(value)?,
            )),
            other => Err(format!("unsupported cursor sort value type: {other}").into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::browse_query::model::{
        SortDirection, SortField, SortKey, serialize_sort_keys,
    };

    fn cursor() -> BrowseCursor {
        BrowseCursor::new(
            serialize_sort_keys(&[SortKey {
                field: SortField::Rating,
                direction: SortDirection::Desc,
            }]),
            Some(CursorValue::Real(8.5)),
            ResultKind::Item,
            ItemId::new().to_string(),
        )
    }

    #[test]
    fn cursor_round_trips_through_its_token() {
        let original = cursor();
        let token = original.encode().expect("encode");
        assert_eq!(BrowseCursor::decode(&token).expect("decode"), original);
    }

    #[test]
    fn null_value_round_trips() {
        let original = BrowseCursor::new(
            serialize_sort_keys(&[SortKey {
                field: SortField::Year,
                direction: SortDirection::Asc,
            }]),
            None,
            ResultKind::Show,
            ShowId::new().to_string(),
        );
        let token = original.encode().expect("encode");
        assert_eq!(BrowseCursor::decode(&token).expect("decode"), original);
    }

    #[test]
    fn uppercase_ids_are_canonicalized() {
        let id = ItemId::new();
        let original = BrowseCursor::new(
            "title_asc",
            Some(CursorValue::Text("x".into())),
            ResultKind::Item,
            id.to_string().to_uppercase(),
        );
        let token = original.encode().expect("encode");
        let decoded = BrowseCursor::decode(&token).expect("decode");
        assert_eq!(decoded.id(), id.as_str());
    }

    #[test]
    fn malformed_tokens_are_rejected() {
        assert!(BrowseCursor::decode("not-json").is_err());
        assert!(BrowseCursor::decode("{}").is_err());
        assert!(
            BrowseCursor::decode(
                r#"{"v":1,"sort":"title_asc","value":null,"kind":"item","id":"nope"}"#
            )
            .is_err()
        );
        assert!(BrowseCursor::decode(&"x".repeat(MAX_CURSOR_TOKEN_LEN + 1)).is_err());
    }

    #[test]
    fn value_type_must_match_the_sort_field() {
        let text_cursor = BrowseCursor::new(
            "title_asc",
            Some(CursorValue::Text("Twin".into())),
            ResultKind::Item,
            ItemId::new().to_string(),
        );
        assert!(text_cursor.validate_for(SortField::Title).is_ok());
        assert!(text_cursor.validate_for(SortField::Rating).is_err());

        let number_cursor = BrowseCursor::new(
            "rating_desc",
            Some(CursorValue::Real(9.1)),
            ResultKind::Item,
            ItemId::new().to_string(),
        );
        assert!(number_cursor.validate_for(SortField::Rating).is_ok());
        assert!(number_cursor.validate_for(SortField::Title).is_err());
    }

    #[test]
    fn null_values_are_rejected_for_non_nullable_sorts() {
        let null_cursor = BrowseCursor::new(
            "added_asc",
            None,
            ResultKind::Item,
            ItemId::new().to_string(),
        );
        assert!(null_cursor.validate_for(SortField::Added).is_err());
        assert!(null_cursor.validate_for(SortField::Year).is_ok());
    }
}
