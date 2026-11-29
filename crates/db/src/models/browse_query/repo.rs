//! Browse query compiler — turns a [`BrowseQuery`] into one items ∪ shows
//! statement.
//!
//! The two branches (non-episode media items, TV shows) select the same sort
//! columns under the same aliases, union, and order — so a page and its count
//! are driven by one predicate and can never disagree. Episodes never surface:
//! a show matches through its episodes' genres/credits and rolls up.
//!
//! Sort/filter expressions read **effective** metadata where a manual override
//! exists (title, year, runtime), so a listing agrees with the detail page the
//! user actually sees rather than the stale provider row.

use super::cursor::{BrowseCursor, CursorValue};
use super::model::{
    expect_bool, expect_number, expect_text, expect_text_list, serialize_sort_keys,
    validate_clause, BrowseQuery, BrowseScope, Conjunction, FilterField, FilterNode,
    FilterOperator, FilterValue, SortDirection, SortField, SortKey,
};
use crate::models::error::ModelError;
use crate::models::media_item::{
    push_library_filter, push_metadata_present_item, push_metadata_present_show,
    push_show_library_filter, ResultKind, SearchMatch,
};
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_filter_on};
use crate::{ItemId, LibraryId, ShowId, UserId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use std::cmp::Ordering;

/// Query-layer inputs the compiler needs alongside the query itself.
pub struct BrowseParams<'a> {
    pub query: &'a BrowseQuery,
    pub restriction: Option<&'a ContentRestriction>,
    /// Granted libraries; `None` is unrestricted (admin). An empty slice hides
    /// everything.
    pub allowed: Option<&'a [LibraryId]>,
    /// The account whose viewer-state filters (`watched`) evaluate. `None`
    /// (guest) matches no watched content.
    pub viewer: Option<&'a UserId>,
    /// Reference "now" (unix seconds) for the sliding `added_within_days`
    /// window — caller-supplied so tests pin time.
    pub now: i64,
}

impl<'a> BrowseParams<'a> {
    /// Assemble the viewer-scoped parameters every compiled query needs.
    ///
    /// Takes the three filter axes directly (not the service-layer `Viewer`)
    /// so the query layer has no dependency on core; the caller maps its
    /// viewer into them.
    pub fn new(
        query: &'a BrowseQuery,
        restriction: Option<&'a ContentRestriction>,
        allowed: Option<&'a [LibraryId]>,
        viewer: Option<&'a UserId>,
        now: i64,
    ) -> Self {
        Self {
            query,
            restriction,
            allowed,
            viewer,
            now,
        }
    }
}

/// Whether the query (sort keys or filter tree) touches an overridable field,
/// so the compiler only adds the override joins it needs.
#[derive(Debug, Default, Clone, Copy)]
struct OverridableFields {
    title: bool,
    year: bool,
    runtime: bool,
}

impl OverridableFields {
    fn any(self) -> bool {
        self.title || self.year || self.runtime
    }
}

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

/// One page of browse matches, ordered by the query's sort keys.
///
/// A convenience wrapper over [`browse_page`] for callers that do not continue
/// with a cursor.
pub async fn browse_matches(
    pool: &SqlitePool,
    params: &BrowseParams<'_>,
) -> Result<Vec<SearchMatch>, ModelError> {
    Ok(browse_page(pool, params).await?.matches)
}

/// One page of browse matches plus its continuation cursor.
///
/// Keyset path: when `query.cursor` is set, the single-key sort is validated
/// against the cursor and each union branch is seeked past the last row and
/// capped at `limit` rows, so paging never materializes or sorts the whole
/// union. Offset path: no cursor (or a fallback sort) — the existing
/// `ORDER BY … LIMIT/OFFSET`.
pub async fn browse_page(
    pool: &SqlitePool,
    params: &BrowseParams<'_>,
) -> Result<BrowsePage, ModelError> {
    let sorts = effective_sorts(params.query);
    let fields = overridable_fields(&sorts, params.query.filter.as_ref());
    let keyset_sort = keyset_sort(&sorts);
    let keyset = match params.query.cursor.as_ref() {
        Some(cursor) => Some(KeysetPlan::new(&sorts, cursor)?),
        None => None,
    };

    let mut builder = QueryBuilder::<Sqlite>::new("SELECT * FROM (");
    push_union(&mut builder, params, &sorts, fields, true, keyset.as_ref())?;
    // The union is wrapped so ORDER BY can reference the sort aliases as real
    // columns (SQLite does not resolve output aliases inside ORDER BY
    // expressions such as `sort_0 IS NULL`).
    builder.push(") ORDER BY ");
    push_order_by(&mut builder, &sorts);
    builder.push(" LIMIT ");
    builder.push_bind(params.query.limit);
    // A cursor already skipped every row up to and including the previous
    // page's last row, so it takes precedence over the client's offset.
    builder.push(" OFFSET ");
    builder.push_bind(if keyset.is_some() {
        0
    } else {
        params.query.offset
    });

    let rows = fetch_page_rows(pool, builder).await?;
    build_page(rows, &sorts, keyset_sort, params.query.limit)
}

/// Total number of matching entries across the two branches — the paged
/// listing's own predicate, so the count can never drift from the page.
pub async fn count_browse_matches(
    pool: &SqlitePool,
    params: &BrowseParams<'_>,
) -> Result<i64, ModelError> {
    let sorts = effective_sorts(params.query);
    let fields = overridable_fields(&sorts, params.query.filter.as_ref());
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM (");
    push_union(&mut builder, params, &sorts, fields, false, None)?;
    builder.push(")");

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// One page of the viewer's favorited media items, ordered by the query's sort
/// keys.
///
/// Favorites are file-level: an episode is a first-class entry here (an
/// exception to the show-rollup rule, ADR-066), so this reads `media_items`
/// directly instead of the items ∪ shows union.
pub async fn browse_favorite_matches(
    pool: &SqlitePool,
    params: &BrowseParams<'_>,
    user_id: &UserId,
) -> Result<Vec<SearchMatch>, ModelError> {
    Ok(browse_favorite_page(pool, params, user_id).await?.matches)
}

/// [`browse_favorite_matches`] with its continuation cursor.
pub async fn browse_favorite_page(
    pool: &SqlitePool,
    params: &BrowseParams<'_>,
    user_id: &UserId,
) -> Result<BrowsePage, ModelError> {
    let sorts = effective_sorts(params.query);
    let fields = overridable_fields(&sorts, params.query.filter.as_ref());
    let keyset_sort = keyset_sort(&sorts);
    let keyset = match params.query.cursor.as_ref() {
        Some(cursor) => Some(KeysetPlan::new(&sorts, cursor)?),
        None => None,
    };

    let mut builder = QueryBuilder::<Sqlite>::new("SELECT * FROM (");
    if keyset.is_some() {
        // Cap the flat branch at one page too, so the outer sort merges a
        // bounded set instead of sorting every favorite after the cursor.
        builder.push("SELECT * FROM (");
    }
    push_favorites_base(
        &mut builder,
        params,
        user_id,
        &sorts,
        fields,
        true,
        keyset.as_ref(),
    )?;
    if let Some(keyset) = &keyset {
        builder.push(" ORDER BY ");
        push_branch_order_by(&mut builder, keyset.key);
        builder.push(" LIMIT ");
        builder.push_bind(params.query.limit);
        builder.push(")");
    }
    builder.push(") ORDER BY ");
    push_order_by(&mut builder, &sorts);
    builder.push(" LIMIT ");
    builder.push_bind(params.query.limit);
    builder.push(" OFFSET ");
    builder.push_bind(if keyset.is_some() {
        0
    } else {
        params.query.offset
    });

    let rows = fetch_page_rows(pool, builder).await?;
    build_page(rows, &sorts, keyset_sort, params.query.limit)
}

/// Total favorited items matching the query — [`browse_favorite_matches`]'s
/// pagination total.
pub async fn count_favorite_matches(
    pool: &SqlitePool,
    params: &BrowseParams<'_>,
    user_id: &UserId,
) -> Result<i64, ModelError> {
    let sorts = effective_sorts(params.query);
    let fields = overridable_fields(&sorts, params.query.filter.as_ref());
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM (");
    push_favorites_base(&mut builder, params, user_id, &sorts, fields, false, None)?;
    builder.push(")");

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// The flat favorites base select — item rows only, no show branch.
fn push_favorites_base(
    b: &mut QueryBuilder<Sqlite>,
    params: &BrowseParams<'_>,
    user_id: &UserId,
    sorts: &[SortKey],
    fields: OverridableFields,
    select_sorts: bool,
    keyset: Option<&KeysetPlan<'_>>,
) -> Result<(), ModelError> {
    b.push("SELECT 'item' AS result_kind, mi.id AS result_id");
    push_sort_columns(b, sorts, Branch::Item, select_sorts);
    b.push(
        " FROM media_items mi \
          JOIN user_favorites f ON f.media_item_id = mi.id AND f.user_id = ",
    );
    b.push_bind(user_id.clone());
    b.push(
        " JOIN libraries l ON l.id = mi.library_id \
          LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id",
    );
    push_override_joins(b, fields);
    b.push(" WHERE 1 = 1");
    push_visibility_item(b, params.allowed, params.restriction);
    push_item_filter(b, params.query.filter.as_ref(), params)?;
    if let Some(keyset) = keyset {
        push_keyset_predicate(b, keyset, Branch::Item);
    }
    Ok(())
}

/// The single sort key keyset pagination can serve, if the query has exactly
/// one and that field is row-local (see [`SortField::supports_keyset`]).
fn keyset_sort(sorts: &[SortKey]) -> Option<SortKey> {
    match sorts {
        [key] if key.field.supports_keyset() => Some(*key),
        _ => None,
    }
}

/// A validated keyset position: the sort it belongs to plus the last row it
/// names.
struct KeysetPlan<'a> {
    key: SortKey,
    cursor: &'a BrowseCursor,
}

impl<'a> KeysetPlan<'a> {
    /// Validate a client-supplied cursor against the query's sort list.
    ///
    /// Every rejection is [`ModelError::InvalidModel`] (API 422) — a cursor that
    /// cannot be honoured must never silently return an arbitrary page.
    fn new(sorts: &[SortKey], cursor: &'a BrowseCursor) -> Result<Self, ModelError> {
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
fn push_keyset_predicate(b: &mut QueryBuilder<Sqlite>, keyset: &KeysetPlan<'_>, branch: Branch) {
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
fn push_branch_order_by(b: &mut QueryBuilder<Sqlite>, key: SortKey) {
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

async fn fetch_page_rows(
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
fn build_page(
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

/// The sort keys actually applied: the caller's, or title ascending by
/// default. A stable `result_kind, result_id` tiebreak is always appended.
fn effective_sorts(query: &BrowseQuery) -> Vec<SortKey> {
    if query.sorts.is_empty() {
        vec![SortKey {
            field: SortField::Title,
            direction: SortDirection::Asc,
        }]
    } else {
        query.sorts.clone()
    }
}

fn overridable_fields(sorts: &[SortKey], filter: Option<&FilterNode>) -> OverridableFields {
    let mut fields = OverridableFields::default();
    for key in sorts {
        match key.field {
            SortField::Title => fields.title = true,
            SortField::Year => fields.year = true,
            SortField::Runtime => fields.runtime = true,
            _ => {}
        }
    }
    if let Some(node) = filter {
        visit_filter_fields(node, &mut fields);
    }
    fields
}

fn visit_filter_fields(node: &FilterNode, fields: &mut OverridableFields) {
    match node {
        FilterNode::Clause { field, .. } => match field {
            FilterField::Title => fields.title = true,
            FilterField::Year => fields.year = true,
            FilterField::Runtime => fields.runtime = true,
            _ => {}
        },
        FilterNode::Group { children, .. } => {
            for child in children {
                visit_filter_fields(child, fields);
            }
        }
    }
}

/// Push the two-branch union. `select_sorts` adds the sort columns (needed for
/// the paged query, unnecessary for the count).
///
/// On the keyset path each branch is additionally seeked past the cursor and
/// capped at one page, so the outer sort only merges at most two pages instead
/// of materializing the whole union.
fn push_union(
    b: &mut QueryBuilder<Sqlite>,
    params: &BrowseParams<'_>,
    sorts: &[SortKey],
    fields: OverridableFields,
    select_sorts: bool,
    keyset: Option<&KeysetPlan<'_>>,
) -> Result<(), ModelError> {
    let branch_limit = keyset.map(|_| params.query.limit);

    // Items branch: non-episode media items.
    if branch_limit.is_some() {
        b.push("SELECT * FROM (");
    }
    b.push("SELECT 'item' AS result_kind, mi.id AS result_id");
    push_sort_columns(b, sorts, Branch::Item, select_sorts);
    b.push(
        " FROM media_items mi \
          JOIN libraries l ON l.id = mi.library_id \
          LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id",
    );
    push_override_joins(b, fields);
    b.push(" WHERE mi.season_id IS NULL");
    push_visibility_item(b, params.allowed, params.restriction);
    push_scope_item(b, &params.query.scope);
    push_item_filter(b, params.query.filter.as_ref(), params)?;
    push_branch_keyset(b, keyset, Branch::Item, branch_limit);

    // Shows branch: a show matches through its episodes.
    b.push(" UNION ALL ");
    if branch_limit.is_some() {
        b.push("SELECT * FROM (");
    }
    b.push("SELECT 'show' AS result_kind, ts.id AS result_id");
    push_sort_columns(b, sorts, Branch::Show, select_sorts);
    b.push(" FROM tv_shows ts JOIN libraries l ON l.id = ts.library_id WHERE 1 = 1");
    push_visibility_show(b, params.allowed, params.restriction);
    push_scope_show(b, &params.query.scope);
    push_show_filter(b, params.query.filter.as_ref(), params)?;
    push_branch_keyset(b, keyset, Branch::Show, branch_limit);

    Ok(())
}

/// Append a branch's keyset predicate and, on the keyset path, its per-branch
/// order + page cap.
fn push_branch_keyset(
    b: &mut QueryBuilder<Sqlite>,
    keyset: Option<&KeysetPlan<'_>>,
    branch: Branch,
    branch_limit: Option<i64>,
) {
    let Some(keyset) = keyset else {
        return;
    };
    push_keyset_predicate(b, keyset, branch);
    let Some(limit) = branch_limit else {
        return;
    };
    b.push(" ORDER BY ");
    push_branch_order_by(b, keyset.key);
    b.push(" LIMIT ");
    b.push_bind(limit);
    b.push(")");
}

/// Push the viewer's library + rating predicates for the item branch.
///
/// Takes the two filter axes directly (rather than [`BrowseParams`]) so the
/// per-collection count batch can reuse the exact predicate without inventing
/// a throwaway [`BrowseQuery`].
pub(super) fn push_visibility_item(
    b: &mut QueryBuilder<Sqlite>,
    allowed: Option<&[LibraryId]>,
    restriction: Option<&ContentRestriction>,
) {
    push_library_filter(b, allowed, "mi");
    push_content_rating_filter(b, restriction);
    push_metadata_present_item(b);
}

/// Push the viewer's library + rating predicates for the show branch.
pub(super) fn push_visibility_show(
    b: &mut QueryBuilder<Sqlite>,
    allowed: Option<&[LibraryId]>,
    restriction: Option<&ContentRestriction>,
) {
    push_show_library_filter(b, allowed);
    push_content_rating_filter_on(b, restriction, "ts.content_rating");
    push_metadata_present_show(b);
}

/// Which branch a sort/filter expression is being built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Branch {
    Item,
    Show,
}

fn push_sort_columns(
    b: &mut QueryBuilder<Sqlite>,
    sorts: &[SortKey],
    branch: Branch,
    select_sorts: bool,
) {
    if !select_sorts {
        return;
    }
    for (i, key) in sorts.iter().enumerate() {
        b.push(", ");
        b.push(sort_expr(key.field, branch));
        b.push(" AS ");
        b.push(format!("sort_{i}"));
    }
}

fn push_order_by(b: &mut QueryBuilder<Sqlite>, sorts: &[SortKey]) {
    for (i, key) in sorts.iter().enumerate() {
        if i > 0 {
            b.push(", ");
        }
        let alias = format!("sort_{i}");
        // NULLs last regardless of direction, then the requested direction.
        b.push(&alias);
        b.push(" IS NULL, ");
        b.push(&alias);
        b.push(match key.direction {
            SortDirection::Asc => " ASC",
            SortDirection::Desc => " DESC",
        });
    }
    // Stable pagination under ties: the id tiebreak follows the primary key's
    // direction, so a "newest first" listing still reads newest-first when two
    // rows share a timestamp — ids are UUIDv7, i.e. time-ordered.
    let direction = sorts
        .first()
        .map(|key| key.direction)
        .unwrap_or(SortDirection::Asc);
    b.push(", result_kind ASC, result_id");
    b.push(match direction {
        SortDirection::Asc => " ASC",
        SortDirection::Desc => " DESC",
    });
}

/// The SQL expression a sort field maps to on one branch.
fn sort_expr(field: SortField, branch: Branch) -> &'static str {
    match (field, branch) {
        (SortField::Title, Branch::Item) => "COALESCE(ov_title.override_value, mm.title)",
        (SortField::Title, Branch::Show) => "ts.title",
        (SortField::Added, Branch::Item) => "mi.created_at",
        (SortField::Added, Branch::Show) => "ts.created_at",
        (SortField::Updated, Branch::Item) => "mm.updated_at",
        (SortField::Updated, Branch::Show) => "ts.updated_at",
        (SortField::Year, Branch::Item) => {
            "COALESCE(CAST(ov_year.override_value AS INTEGER), mm.year)"
        }
        (SortField::Year, Branch::Show) => "ts.year",
        (SortField::ReleaseDate, Branch::Item) => "mm.air_date",
        (SortField::ReleaseDate, Branch::Show) => "ts.first_aired",
        (SortField::Rating, Branch::Item) => "mm.vote_average",
        (SortField::Rating, Branch::Show) => "ts.score",
        (SortField::MarinerPopularity, Branch::Item) => "mm.mariner_popularity",
        (SortField::MarinerPopularity, Branch::Show) => "ts.mariner_popularity",
        (SortField::MarinerScore, Branch::Item) => "mm.mariner_score",
        (SortField::MarinerScore, Branch::Show) => "ts.mariner_score",
        (SortField::Runtime, Branch::Item) => {
            "COALESCE(CAST(ov_runtime.override_value AS INTEGER), mm.runtime)"
        }
        (SortField::Runtime, Branch::Show) => "ts.average_runtime",
        (SortField::Size, Branch::Item) => "mi.size",
        (SortField::Size, Branch::Show) => {
            "(SELECT COALESCE(SUM(emi.size), 0) FROM media_items emi \
              JOIN tv_seasons tvs ON tvs.id = emi.season_id WHERE tvs.show_id = ts.id)"
        }
        (SortField::EpisodeCount, Branch::Show) => {
            "(SELECT COUNT(*) FROM media_items emi \
              JOIN tv_seasons tvs ON tvs.id = emi.season_id WHERE tvs.show_id = ts.id)"
        }
        (SortField::SeasonCount, Branch::Show) => {
            "(SELECT COUNT(*) FROM tv_seasons tvs WHERE tvs.show_id = ts.id)"
        }
        (SortField::NextAirDate, Branch::Show) => "ts.next_aired",
        // Show-only fields are absent on items, and vice versa.
        _ => "NULL",
    }
}

fn push_override_joins(b: &mut QueryBuilder<Sqlite>, fields: OverridableFields) {
    if !fields.any() {
        return;
    }
    if fields.title {
        b.push(
            " LEFT JOIN metadata_overrides ov_title \
              ON ov_title.media_item_id = mi.id AND ov_title.field_name = 'title'",
        );
    }
    if fields.year {
        b.push(
            " LEFT JOIN metadata_overrides ov_year \
              ON ov_year.media_item_id = mi.id AND ov_year.field_name = 'year'",
        );
    }
    if fields.runtime {
        b.push(
            " LEFT JOIN metadata_overrides ov_runtime \
              ON ov_runtime.media_item_id = mi.id AND ov_runtime.field_name = 'runtime'",
        );
    }
}

/// Push the scope predicate for the item branch (non-episode items).
fn push_scope_item(b: &mut QueryBuilder<Sqlite>, scope: &BrowseScope) {
    match scope {
        BrowseScope::Library(id) => {
            b.push(" AND mi.library_id = ");
            b.push_bind(id.clone());
        }
        BrowseScope::Genre(id) => {
            b.push(
                " AND EXISTS (SELECT 1 FROM media_item_genres mig \
                  WHERE mig.media_item_id = mi.id AND mig.genre_id = ",
            );
            b.push_bind(id.clone());
            b.push(")");
        }
        BrowseScope::Person(id) => {
            b.push(" AND mi.id IN (SELECT media_item_id FROM media_item_cast WHERE person_id = ");
            b.push_bind(id.clone());
            b.push(" UNION SELECT media_item_id FROM media_item_crew WHERE person_id = ");
            b.push_bind(id.clone());
            b.push(")");
        }
        BrowseScope::Collection(id) => {
            b.push(
                " AND EXISTS (SELECT 1 FROM collection_items ci \
                  WHERE ci.media_item_id = mi.id AND ci.collection_id = ",
            );
            b.push_bind(id.clone());
            b.push(")");
        }
        BrowseScope::Favorites => {
            // Favorites are file-level: only the item branch can match.
            b.push(" AND 1 = 0");
        }
        BrowseScope::All => {}
    }
}

/// Push the scope predicate for the show branch (rolls up episodes).
fn push_scope_show(b: &mut QueryBuilder<Sqlite>, scope: &BrowseScope) {
    match scope {
        BrowseScope::Library(id) => {
            b.push(" AND ts.library_id = ");
            b.push_bind(id.clone());
        }
        BrowseScope::Genre(id) => {
            b.push(
                " AND EXISTS (SELECT 1 FROM tv_seasons tvs \
                  JOIN media_items emi ON emi.season_id = tvs.id \
                  JOIN media_item_genres mig ON mig.media_item_id = emi.id \
                  WHERE tvs.show_id = ts.id AND mig.genre_id = ",
            );
            b.push_bind(id.clone());
            b.push(")");
        }
        BrowseScope::Person(id) => {
            b.push(
                " AND (EXISTS (SELECT 1 FROM tv_seasons tvs \
                     JOIN media_items emi ON emi.season_id = tvs.id \
                     JOIN media_item_cast mic ON mic.media_item_id = emi.id \
                     WHERE tvs.show_id = ts.id AND mic.person_id = ",
            );
            b.push_bind(id.clone());
            b.push(
                ") OR EXISTS (SELECT 1 FROM tv_seasons tvs \
                     JOIN media_items emi ON emi.season_id = tvs.id \
                     JOIN media_item_crew micr ON micr.media_item_id = emi.id \
                     WHERE tvs.show_id = ts.id AND micr.person_id = ",
            );
            b.push_bind(id.clone());
            b.push("))");
        }
        BrowseScope::Collection(id) => {
            // A show is in a collection when it is a direct member **or** any
            // of its episodes is — collections accept both membership kinds.
            b.push(
                " AND (EXISTS (SELECT 1 FROM collection_items ci \
                  WHERE ci.show_id = ts.id AND ci.collection_id = ",
            );
            b.push_bind(id.clone());
            b.push(
                ") OR EXISTS (SELECT 1 FROM tv_seasons tvs \
                  JOIN media_items emi ON emi.season_id = tvs.id \
                  JOIN collection_items ci ON ci.media_item_id = emi.id \
                  WHERE tvs.show_id = ts.id AND ci.collection_id = ",
            );
            b.push_bind(id.clone());
            b.push("))");
        }
        BrowseScope::Favorites | BrowseScope::All => {}
    }
}

/// Append the filter tree to the item branch.
fn push_item_filter(
    b: &mut QueryBuilder<Sqlite>,
    filter: Option<&FilterNode>,
    params: &BrowseParams<'_>,
) -> Result<(), ModelError> {
    if let Some(node) = filter {
        b.push(" AND ");
        push_predicate(b, node, Branch::Item, params)?;
    }
    Ok(())
}

/// Append the filter tree to the show branch.
fn push_show_filter(
    b: &mut QueryBuilder<Sqlite>,
    filter: Option<&FilterNode>,
    params: &BrowseParams<'_>,
) -> Result<(), ModelError> {
    if let Some(node) = filter {
        b.push(" AND ");
        push_predicate(b, node, Branch::Show, params)?;
    }
    Ok(())
}

/// Push one predicate expression (no leading `AND`) for a branch.
fn push_predicate(
    b: &mut QueryBuilder<Sqlite>,
    node: &FilterNode,
    branch: Branch,
    params: &BrowseParams<'_>,
) -> Result<(), ModelError> {
    match node {
        FilterNode::Clause {
            field,
            operator,
            value,
        } => push_clause(b, *field, *operator, value, branch, params),
        FilterNode::Group {
            conjunction,
            children,
        } => {
            if children.is_empty() {
                return Err(ModelError::InvalidModel(
                    "filter group requires at least one child",
                ));
            }
            b.push("(");
            for (i, child) in children.iter().enumerate() {
                if i > 0 {
                    b.push(match conjunction {
                        Conjunction::And => " AND ",
                        Conjunction::Or => " OR ",
                    });
                }
                push_predicate(b, child, branch, params)?;
            }
            b.push(")");
            Ok(())
        }
    }
}

/// One clause → its branch-specific predicate.
fn push_clause(
    b: &mut QueryBuilder<Sqlite>,
    field: FilterField,
    operator: FilterOperator,
    value: &FilterValue,
    branch: Branch,
    params: &BrowseParams<'_>,
) -> Result<(), ModelError> {
    validate_clause(field, operator, value)?;
    match field {
        FilterField::Title => {
            let expr = match branch {
                Branch::Item => "COALESCE(ov_title.override_value, mm.title)",
                Branch::Show => "ts.title",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::Kind => push_scalar(b, "l.type", operator, value),
        FilterField::Year => {
            let expr = match branch {
                Branch::Item => "COALESCE(CAST(ov_year.override_value AS INTEGER), mm.year)",
                Branch::Show => "ts.year",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::Rating => {
            let expr = match branch {
                Branch::Item => "mm.vote_average",
                Branch::Show => "ts.score",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::Runtime => {
            let expr = match branch {
                Branch::Item => "COALESCE(CAST(ov_runtime.override_value AS INTEGER), mm.runtime)",
                Branch::Show => "ts.average_runtime",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::Added => {
            let expr = match branch {
                Branch::Item => "mi.created_at",
                Branch::Show => "ts.created_at",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::AddedWithinDays => {
            let days = expect_number(value)?;
            let expr = match branch {
                Branch::Item => "mi.created_at",
                Branch::Show => "ts.created_at",
            };
            b.push(expr);
            b.push(" >= ");
            b.push_bind(params.now - days * 86_400);
            Ok(())
        }
        FilterField::Watched => {
            let watched = expect_bool(value)?;
            let Some(viewer) = params.viewer else {
                // No account (guest) has no playback state: `watched` is false
                // for everything, so `watched = true` matches nothing.
                b.push(if watched { "0" } else { "1" });
                return Ok(());
            };
            if !watched {
                b.push("NOT ");
            }
            match branch {
                Branch::Item => {
                    b.push(
                        "EXISTS (SELECT 1 FROM playback_state ps \
                          WHERE ps.media_item_id = mi.id AND ps.user_id = ",
                    );
                    b.push_bind(viewer.clone());
                    b.push(" AND ps.completed = 1)");
                }
                Branch::Show => {
                    b.push(
                        "EXISTS (SELECT 1 FROM tv_seasons tvs \
                          JOIN media_items emi ON emi.season_id = tvs.id \
                          JOIN playback_state ps ON ps.media_item_id = emi.id \
                          WHERE tvs.show_id = ts.id AND ps.user_id = ",
                    );
                    b.push_bind(viewer.clone());
                    b.push(" AND ps.completed = 1)");
                }
            }
            Ok(())
        }
        FilterField::Company => {
            let text = expect_text(value)?;
            b.push("EXISTS (SELECT 1 FROM ");
            match branch {
                Branch::Item => {
                    b.push(
                        "media_item_companies mic \
                          JOIN companies c ON c.id = mic.company_id \
                          WHERE mic.media_item_id = mi.id AND UPPER(c.name) LIKE '%' || UPPER(",
                    );
                }
                Branch::Show => {
                    b.push(
                        "tv_seasons tvs \
                          JOIN media_items emi ON emi.season_id = tvs.id \
                          JOIN media_item_companies mic ON mic.media_item_id = emi.id \
                          JOIN companies c ON c.id = mic.company_id \
                          WHERE tvs.show_id = ts.id AND UPPER(c.name) LIKE '%' || UPPER(",
                    );
                }
            }
            b.push_bind(text.to_owned());
            b.push(") || '%')");
            Ok(())
        }
        FilterField::Network => {
            let text = expect_text(value)?;
            match branch {
                // A movie has no network — the show branch is the only match.
                Branch::Item => {
                    b.push("0");
                }
                Branch::Show => {
                    b.push("UPPER(ts.original_network) LIKE '%' || UPPER(");
                    b.push_bind(text.to_owned());
                    b.push(") || '%'");
                }
            }
            Ok(())
        }
        FilterField::OriginalLanguage | FilterField::Country => {
            let expr = match (field, branch) {
                (FilterField::OriginalLanguage, Branch::Item) => "mm.original_language",
                (FilterField::OriginalLanguage, Branch::Show) => "ts.original_language",
                (_, Branch::Item) => "mm.original_country",
                (_, Branch::Show) => "ts.original_country",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::ReleaseDate => {
            let expr = match branch {
                Branch::Item => "mm.air_date",
                Branch::Show => "ts.first_aired",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::ContentRating => {
            let expr = match branch {
                Branch::Item => "mm.content_rating",
                Branch::Show => "ts.content_rating",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::Library => {
            let expr = match branch {
                Branch::Item => "mi.library_id",
                Branch::Show => "ts.library_id",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::MarinerScore => {
            let expr = match branch {
                Branch::Item => "mm.mariner_score",
                Branch::Show => "ts.mariner_score",
            };
            push_scalar(b, expr, operator, value)
        }
        FilterField::ProviderScore => {
            let FilterValue::ProviderScore {
                provider,
                metric,
                threshold,
            } = value
            else {
                return Err(ModelError::InvalidModel(
                    "provider_score expects a provider-score value",
                ));
            };
            let entity_type = match branch {
                Branch::Item => "movie",
                Branch::Show => "show",
            };
            let id_expr = match branch {
                Branch::Item => "mi.id",
                Branch::Show => "ts.id",
            };
            let comparison = match operator {
                FilterOperator::Gt => " > ",
                FilterOperator::Gte => " >= ",
                FilterOperator::Lt => " < ",
                FilterOperator::Lte => " <= ",
                _ => {
                    return Err(ModelError::InvalidModel(
                        "provider_score accepts only comparison operators",
                    ))
                }
            };
            b.push("EXISTS (SELECT 1 FROM provider_scores ps WHERE ps.entity_type = ");
            b.push_bind(entity_type);
            b.push(" AND ps.entity_id = ");
            b.push(id_expr);
            b.push(" AND ps.provider = ");
            b.push_bind(provider.to_ascii_lowercase());
            b.push(" AND ps.metric = ");
            b.push_bind(metric.as_str());
            b.push(" AND ps.normalized");
            b.push(comparison);
            b.push_bind(*threshold);
            b.push(")");
            Ok(())
        }
        FilterField::Genre => {
            let ids = expect_text_list(operator, value)?;
            let (prefix, suffix) = match operator {
                FilterOperator::In => ("EXISTS (", ")"),
                FilterOperator::NotIn => ("NOT EXISTS (", ")"),
                _ => {
                    return Err(ModelError::InvalidModel(
                        "genre accepts only 'in' or 'not_in'",
                    ))
                }
            };
            b.push(prefix);
            match branch {
                Branch::Item => {
                    b.push("SELECT 1 FROM media_item_genres mig WHERE mig.media_item_id = mi.id AND mig.genre_id IN (");
                }
                Branch::Show => {
                    b.push(
                        "SELECT 1 FROM tv_seasons tvs \
                          JOIN media_items emi ON emi.season_id = tvs.id \
                          JOIN media_item_genres mig ON mig.media_item_id = emi.id \
                          WHERE tvs.show_id = ts.id AND mig.genre_id IN (",
                    );
                }
            }
            push_text_list(b, ids);
            b.push(")");
            b.push(suffix);
            Ok(())
        }
        FilterField::Person => {
            let ids = expect_text_list(operator, value)?;
            let (prefix, suffix) = match operator {
                FilterOperator::In => ("EXISTS (", ")"),
                FilterOperator::NotIn => ("NOT EXISTS (", ")"),
                _ => {
                    return Err(ModelError::InvalidModel(
                        "person accepts only 'in' or 'not_in'",
                    ))
                }
            };
            b.push(prefix);
            match branch {
                Branch::Item => {
                    b.push(
                        "SELECT 1 FROM media_item_cast mic \
                          WHERE mic.media_item_id = mi.id AND mic.person_id IN (",
                    );
                    push_text_list(b, ids);
                    b.push(
                        ") UNION SELECT 1 FROM media_item_crew micr \
                          WHERE micr.media_item_id = mi.id AND micr.person_id IN (",
                    );
                    push_text_list(b, ids);
                    b.push(")");
                }
                Branch::Show => {
                    b.push(
                        "SELECT 1 FROM tv_seasons tvs \
                          JOIN media_items emi ON emi.season_id = tvs.id \
                          LEFT JOIN media_item_cast mic ON mic.media_item_id = emi.id \
                          LEFT JOIN media_item_crew micr ON micr.media_item_id = emi.id \
                          WHERE tvs.show_id = ts.id AND (mic.person_id IN (",
                    );
                    push_text_list(b, ids);
                    b.push(") OR micr.person_id IN (");
                    push_text_list(b, ids);
                    b.push("))");
                }
            }
            b.push(suffix);
            Ok(())
        }
    }
}

/// A scalar comparison against a column expression. Nullable columns never
/// match a comparison against NULL; `not_in`/`not_eq` are no different (SQL
/// three-valued logic) — callers that want unrated content to survive a
/// negative filter must say so with an explicit OR group.
fn push_scalar(
    b: &mut QueryBuilder<Sqlite>,
    expr: &str,
    operator: FilterOperator,
    value: &FilterValue,
) -> Result<(), ModelError> {
    match operator {
        FilterOperator::In | FilterOperator::NotIn => {
            let values = expect_text_list(operator, value)?;
            b.push(expr);
            b.push(if operator == FilterOperator::In {
                " IN ("
            } else {
                " NOT IN ("
            });
            push_text_list(b, values);
            b.push(")");
        }
        FilterOperator::Contains => {
            let text = expect_text(value)?;
            b.push("UPPER(");
            b.push(expr);
            b.push(") LIKE '%' || UPPER(");
            b.push_bind(text.to_owned());
            b.push(") || '%'");
        }
        FilterOperator::Eq
        | FilterOperator::NotEq
        | FilterOperator::Gt
        | FilterOperator::Gte
        | FilterOperator::Lt
        | FilterOperator::Lte => {
            b.push(expr);
            // The match above destructured exactly these six operators, so the
            // comparison is exhaustive without a panicking fallback.
            b.push(match operator {
                FilterOperator::Eq => " = ",
                FilterOperator::NotEq => " <> ",
                FilterOperator::Gt => " > ",
                FilterOperator::Gte => " >= ",
                FilterOperator::Lt => " < ",
                FilterOperator::Lte => " <= ",
                FilterOperator::In | FilterOperator::NotIn | FilterOperator::Contains => {
                    return Err(ModelError::InvalidModel(
                        "this filter accepts only comparison operators",
                    ));
                }
            });
            push_scalar_bind(b, value)?;
        }
    }
    Ok(())
}

fn push_scalar_bind(b: &mut QueryBuilder<Sqlite>, value: &FilterValue) -> Result<(), ModelError> {
    match value {
        FilterValue::Text(v) => {
            b.push_bind(v.clone());
        }
        FilterValue::Number(v) => {
            b.push_bind(*v);
        }
        FilterValue::Float(v) => {
            b.push_bind(*v);
        }
        FilterValue::Bool(v) => {
            b.push_bind(*v);
        }
        FilterValue::TextList(_) => {
            return Err(ModelError::InvalidModel(
                "a list value needs 'in' or 'not_in'",
            ))
        }
        FilterValue::ProviderScore { .. } => {
            return Err(ModelError::InvalidModel(
                "a provider-score value needs the provider_score field",
            ))
        }
    }
    Ok(())
}

fn push_text_list(b: &mut QueryBuilder<Sqlite>, values: &[String]) {
    if values.is_empty() {
        b.push("SELECT 1 WHERE 0");
        return;
    }
    let mut separated = b.separated(", ");
    for value in values {
        separated.push_bind(value.clone());
    }
}
