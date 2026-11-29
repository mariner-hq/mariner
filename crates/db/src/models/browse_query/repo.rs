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

use super::filters::{push_item_filter, push_show_filter};
use super::keyset::{
    build_page, fetch_page_rows, keyset_sort, push_branch_order_by, push_keyset_predicate,
    KeysetPlan,
};
use super::model::{
    BrowseQuery, BrowseScope, FilterField, FilterNode, SortDirection, SortField, SortKey,
};
use crate::models::error::ModelError;
use crate::models::media_item::{
    push_library_filter, push_metadata_present_item, push_metadata_present_show,
    push_show_library_filter, SearchMatch,
};
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_filter_on};
use crate::{LibraryId, UserId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

pub use super::keyset::BrowsePage;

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
/// Favorites are file-level: an episode is a first-class entry here (the
/// deliberate exception to the show-rollup rule), so this reads `media_items`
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
pub(super) enum Branch {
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
pub(super) fn sort_expr(field: SortField, branch: Branch) -> &'static str {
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
