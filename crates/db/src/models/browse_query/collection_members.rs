//! Grouped per-collection member counts.
//!
//! A collection card's count must be the count of the page it opens, so this
//! module reuses the [`super::repo`] visibility helpers rather than
//! re-deriving the predicate. It lives beside the compiler (rather than in the
//! collection repo) to make that coupling explicit.

use super::repo::{push_visibility_item, push_visibility_show};
use crate::models::error::ModelError;
use crate::{CollectionId, LibraryId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use std::collections::HashMap;

/// Per-collection member counts for many collections in one grouped query.
///
/// The predicate is assembled from the very same visibility helpers
/// [`super::repo::count_browse_matches`] uses (`push_library_filter`,
/// `push_content_rating_filter`, `push_metadata_present_item`, and
/// [`push_visibility_show`]) and mirrors the `BrowseScope::Collection` scope
/// exactly: a collection's members are its non-episode media items plus its
/// shows — direct show members and shows reached through a member episode —
/// deduplicated per collection. **Invariant: this predicate must stay in
/// lockstep with `push_visibility_item` / `push_visibility_show` /
/// `push_scope_*` in [`super::repo`]; changing one without the other lets a
/// collection card's count drift from the page it opens.**
///
/// Only collections with at least one visible member appear in the result;
/// callers treat a missing id as zero. `allowed`/`restriction` are the
/// viewer's grant and parental-ceiling axes (`None` = unrestricted).
pub async fn count_collection_members(
    pool: &SqlitePool,
    collection_ids: &[CollectionId],
    allowed: Option<&[LibraryId]>,
    restriction: Option<&ContentRestriction>,
) -> Result<HashMap<CollectionId, i64>, ModelError> {
    if collection_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let mut builder =
        QueryBuilder::<Sqlite>::new("SELECT collection_id, COUNT(*) AS member_count FROM (");

    // Items branch: non-episode media items, exactly the union's item branch.
    builder.push(
        "SELECT ci.collection_id AS collection_id, 'item' AS kind, mi.id AS member_id \
         FROM collection_items ci \
         JOIN media_items mi ON mi.id = ci.media_item_id \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.season_id IS NULL",
    );
    push_visibility_item(&mut builder, allowed, restriction);
    push_collection_id_filter(&mut builder, collection_ids);

    // Shows branch, direct membership: `collection_items.show_id` names the
    // show itself. Both show sub-branches skip episode membership because an
    // episode is never a first-class collection entry.
    builder.push(
        " UNION SELECT ci.collection_id AS collection_id, 'show' AS kind, ts.id AS member_id \
          FROM collection_items ci \
          JOIN tv_shows ts ON ts.id = ci.show_id \
          JOIN libraries l ON l.id = ts.library_id \
          WHERE 1 = 1",
    );
    push_visibility_show(&mut builder, allowed, restriction);
    push_collection_id_filter(&mut builder, collection_ids);

    // Shows branch, episode membership: a show is a member when any of its
    // episodes is. UNION (not UNION ALL) dedupes a show that is also a direct
    // member or has several member episodes.
    builder.push(
        " UNION SELECT ci.collection_id AS collection_id, 'show' AS kind, ts.id AS member_id \
          FROM collection_items ci \
          JOIN media_items mi ON mi.id = ci.media_item_id \
          JOIN tv_seasons tvs ON tvs.id = mi.season_id \
          JOIN tv_shows ts ON ts.id = tvs.show_id \
          JOIN libraries l ON l.id = ts.library_id \
          WHERE 1 = 1",
    );
    push_visibility_show(&mut builder, allowed, restriction);
    push_collection_id_filter(&mut builder, collection_ids);

    builder.push(") GROUP BY collection_id");

    let rows: Vec<(CollectionId, i64)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().collect())
}

/// `AND ci.collection_id IN (…)` — the per-branch restriction to the batch of
/// collections being counted.
fn push_collection_id_filter(builder: &mut QueryBuilder<Sqlite>, collection_ids: &[CollectionId]) {
    builder.push(" AND ci.collection_id IN (");
    let mut separated = builder.separated(", ");
    for id in collection_ids {
        separated.push_bind(id.clone());
    }
    builder.push(")");
}
