//! Per-collection member counts, reusing the browse repo's visibility helpers
//! so a collection card's count matches the page it opens.

use super::repo::{push_visibility_item, push_visibility_show};
use crate::models::error::ModelError;
use crate::{CollectionId, LibraryId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use std::collections::HashMap;

/// Counts visible members per collection. Must stay in lockstep with
/// `push_visibility_*` in `super::repo` or the card's count drifts from the
/// page it opens; a collection with no visible member is absent (count zero).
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

    // Both show sub-branches skip episode membership: an episode is never a
    // first-class collection entry.
    builder.push(
        " UNION SELECT ci.collection_id AS collection_id, 'show' AS kind, ts.id AS member_id \
          FROM collection_items ci \
          JOIN tv_shows ts ON ts.id = ci.show_id \
          JOIN libraries l ON l.id = ts.library_id \
          WHERE 1 = 1",
    );
    push_visibility_show(&mut builder, allowed, restriction);
    push_collection_id_filter(&mut builder, collection_ids);

    // UNION (not UNION ALL) dedupes a show that is also a direct member or has
    // several member episodes.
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

/// Restricts each branch to the batch of collections being counted.
fn push_collection_id_filter(builder: &mut QueryBuilder<Sqlite>, collection_ids: &[CollectionId]) {
    builder.push(" AND ci.collection_id IN (");
    let mut separated = builder.separated(", ");
    for id in collection_ids {
        separated.push_bind(id.clone());
    }
    builder.push(")");
}
