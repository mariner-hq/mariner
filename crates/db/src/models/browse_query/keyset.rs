//! Keyset pagination for the compound browse engine.
//!
//! A page is ordered by `(sort value, result_kind, result_id)` — the primary
//! sort expression, then the union branch (`item` < `show`), then the row id in
//! the sort's direction. That tuple is a total order, so the last row of a page
//! is a position the next page can seek past without repeating or skipping a
//! row, even when thousands of rows share a sort value.
//!
//! Only a single-key sort on a row-local field is keyset-served (see
//! [`SortField::supports_keyset`]). Each union branch is seeked past the cursor
//! and capped at one page, so the outer merge sorts at most two pages instead
//! of the whole union. Multi-key and per-show aggregate sorts keep `OFFSET`
//! pagination and never mint a cursor.

use super::cursor::{BrowseCursor, CursorValue};
use super::model::{serialize_sort_keys, SortDirection, SortKey};
use super::repo::{sort_expr, Branch};
use crate::models::error::ModelError;
use crate::models::media_item::{ResultKind, SearchMatch};
use crate::{ItemId, ShowId};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use std::cmp::Ordering;

/// One page of browse matches, ordered by the query's sort keys, plus the
/// opaque position of its last row.
///
/// `next_cursor` is `None` on the last page and whenever the sort cannot be
/// served by keyset pagination (multi-key or per-show aggregate sorts); those
/// requests page with `OFFSET` only.
#[derive(Debug, Default)]
pub struct BrowsePage {
    pub matches: Vec<SearchMatch>,
    pub next_cursor: Option<String>,
}

/// The single sort key keyset pagination can serve, if the query has exactly
/// one and that field is row-local (see [`SortField::supports_keyset`]).
pub(super) fn keyset_sort(sorts: &[SortKey]) -> Option<SortKey> {
    match sorts {
        [key] if key.field.supports_keyset() => Some(*key),
        _ => None,
    }
}

/// A validated keyset position: the sort it belongs to plus the last row it
/// names.
pub(super) struct KeysetPlan<'a> {
    pub(super) key: SortKey,
    cursor: &'a BrowseCursor,
}

impl<'a> KeysetPlan<'a> {
    /// Validate a client-supplied cursor against the query's sort list.
    ///
    /// Every rejection is [`ModelError::InvalidModel`] (API 422) — a cursor that
    /// cannot be honoured must never silently return an arbitrary page.
    pub(super) fn new(sorts: &[SortKey], cursor: &'a BrowseCursor) -> Result<Self, ModelError> {
        let Some(key) = keyset_sort(sorts) else {
            return Err(ModelError::InvalidModel(
                "cursor pagination supports single-key sorts only; use offset for this sort",
            ));
        };
        if cursor.sort() != serialize_sort_keys(sorts) {
            return Err(ModelError::InvalidModel(
                "cursor does not belong to the requested sort order",
            ));
        }
        cursor.validate_for(key.field)?;
        Ok(Self { key, cursor })
    }
}

/// Push the keyset predicate for one union branch: every row strictly after
/// the cursor in `(sort value, result_kind, result_id)` order.
///
/// The order is NULLs-last, so a row with a NULL sort value is after every
/// non-NULL one; within an equal sort value the `(result_kind, result_id)` tie
/// is compared directly (the branch's kind is a literal, so the comparison is
/// decided at build time for the two unequal-kind cases).
pub(super) fn push_keyset_predicate(
    b: &mut QueryBuilder<Sqlite>,
    keyset: &KeysetPlan<'_>,
    branch: Branch,
) {
    let field = keyset.key.field;
    let expr = sort_expr(field, branch);
    let op = match keyset.key.direction {
        SortDirection::Asc => " > ",
        SortDirection::Desc => " < ",
    };
    b.push(" AND (");
    match keyset.cursor.value() {
        Some(value) => {
            b.push("(");
            b.push(expr);
            b.push(op);
            push_cursor_value(b, value);
            b.push(")");
            if !field.is_non_nullable() {
                b.push(" OR (");
                b.push(expr);
                b.push(" IS NULL)");
            }
            b.push(" OR ((");
            b.push(expr);
            b.push(" = ");
            push_cursor_value(b, value);
            b.push(") AND ");
            push_tie_after_cursor(b, branch, keyset.key.direction, keyset.cursor);
            b.push(")");
        }
        None => {
            b.push("(");
            b.push(expr);
            b.push(" IS NULL) AND ");
            push_tie_after_cursor(b, branch, keyset.key.direction, keyset.cursor);
        }
    }
    b.push(")");
}

/// The `(result_kind, result_id)` half of the keyset comparison.
fn push_tie_after_cursor(
    b: &mut QueryBuilder<Sqlite>,
    branch: Branch,
    direction: SortDirection,
    cursor: &BrowseCursor,
) {
    let branch_kind = match branch {
        Branch::Item => ResultKind::Item,
        Branch::Show => ResultKind::Show,
    };
    // `result_kind` always orders ASC, so the branch's literal decides the
    // comparison unless both rows are the same kind.
    match branch_kind.as_str().cmp(cursor.kind().as_str()) {
        Ordering::Greater => {
            b.push("1");
        }
        Ordering::Less => {
            b.push("0");
        }
        Ordering::Equal => {
            b.push(match branch {
                Branch::Item => "mi.id",
                Branch::Show => "ts.id",
            });
            b.push(match direction {
                SortDirection::Asc => " > ",
                SortDirection::Desc => " < ",
            });
            b.push_bind(cursor.id().to_owned());
        }
    };
}

fn push_cursor_value(b: &mut QueryBuilder<Sqlite>, value: &CursorValue) {
    match value {
        CursorValue::Text(value) => {
            b.push_bind(value.clone());
        }
        CursorValue::Integer(value) => {
            b.push_bind(*value);
        }
        CursorValue::Real(value) => {
            b.push_bind(*value);
        }
    }
}

/// Order one branch's keyset-limited page. The branch kind is a literal, so
/// only the sort value and the id tiebreak appear.
pub(super) fn push_branch_order_by(b: &mut QueryBuilder<Sqlite>, key: SortKey) {
    if !key.field.is_non_nullable() {
        b.push("sort_0 IS NULL, ");
    }
    b.push("sort_0");
    b.push(match key.direction {
        SortDirection::Asc => " ASC",
        SortDirection::Desc => " DESC",
    });
    b.push(", result_id");
    b.push(match key.direction {
        SortDirection::Asc => " ASC",
        SortDirection::Desc => " DESC",
    });
}

/// One row of a page: the typed match plus its primary sort value (the cursor
/// payload).
#[derive(sqlx::FromRow)]
struct PageRow {
    result_kind: ResultKind,
    result_id: String,
    sort_0: Option<CursorValue>,
}

/// Fetch a page and decode each row into its typed match + sort value.
pub(super) async fn fetch_page_rows(
    pool: &SqlitePool,
    mut builder: QueryBuilder<Sqlite>,
) -> Result<Vec<(SearchMatch, Option<CursorValue>)>, ModelError> {
    let rows = builder
        .build_query_as::<PageRow>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rows.into_iter()
        .map(|row| {
            let matched = match row.result_kind {
                ResultKind::Item => SearchMatch::Item(ItemId::parse_str(&row.result_id)?),
                ResultKind::Show => SearchMatch::Show(ShowId::parse_str(&row.result_id)?),
            };
            Ok((matched, row.sort_0))
        })
        .collect()
}

/// Turn fetched rows into a page plus its continuation cursor.
pub(super) fn build_page(
    rows: Vec<(SearchMatch, Option<CursorValue>)>,
    sorts: &[SortKey],
    keyset_sort: Option<SortKey>,
    limit: i64,
) -> Result<BrowsePage, ModelError> {
    // Only a full page can have a successor; a short page is the last one.
    // A non-finite REAL sort value cannot be represented in JSON, so such a
    // page simply carries no cursor (the client keeps paging by offset) rather
    // than failing the request.
    let next_cursor = match (keyset_sort, rows.len() as i64 == limit, rows.last()) {
        (Some(_), true, Some((last, value))) if cursor_value_is_encodable(value) => Some(
            BrowseCursor::new(
                serialize_sort_keys(sorts),
                value.clone(),
                last.kind(),
                last.id(),
            )
            .encode()?,
        ),
        _ => None,
    };
    Ok(BrowsePage {
        matches: rows.into_iter().map(|(matched, _)| matched).collect(),
        next_cursor,
    })
}

/// JSON has no `NaN`/`Infinity`; a REAL sort value outside the finite range
/// disqualifies the page from minting a cursor.
fn cursor_value_is_encodable(value: &Option<CursorValue>) -> bool {
    match value {
        Some(CursorValue::Real(value)) => value.is_finite(),
        _ => true,
    }
}
