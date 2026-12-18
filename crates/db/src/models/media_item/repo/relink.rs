use super::*;

/// Candidate rows for a rename/move relink by strong filesystem identity,
/// across every library of the same type.
pub async fn find_relink_candidates_by_inode(
    pool: &SqlitePool,
    library_type: &str,
    device_id: i64,
    inode: i64,
) -> Result<Vec<RelinkCandidate>, ModelError> {
    sqlx::query_as::<_, RelinkCandidate>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, mi.missing_since, \
                mi.season_id, mi.episode_number, mi.device_id, mi.inode \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE l.type = ?1 AND mi.device_id = ?2 AND mi.inode = ?3",
    )
    .bind(library_type)
    .bind(device_id)
    .bind(inode)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Whichever present row occupies an episode slot (the unique index guarantees
/// at most one).
pub async fn find_present_item_by_slot(
    pool: &SqlitePool,
    season_id: &SeasonId,
    episode_number: i64,
) -> Result<Option<(ItemId, String)>, ModelError> {
    sqlx::query_as::<_, (ItemId, String)>(
        "SELECT id, path FROM media_items \
          WHERE season_id = ?1 AND episode_number = ?2 AND missing_since IS NULL LIMIT 1",
    )
    .bind(season_id)
    .bind(episode_number)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Older missing rows in other same-type libraries matching the weak
/// `(size, mtime)` identity. The scanner verifies uniqueness and old-path
/// absence before relinking.
pub async fn find_missing_relink_candidates_by_size_mtime(
    pool: &SqlitePool,
    library_type: &str,
    size: i64,
    mtime: i64,
) -> Result<Vec<RelinkCandidate>, ModelError> {
    sqlx::query_as::<_, RelinkCandidate>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, mi.missing_since, \
                mi.season_id, mi.episode_number, mi.device_id, mi.inode \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE l.type = ?1 AND mi.missing_since IS NOT NULL \
           AND mi.size = ?2 AND mi.mtime = ?3",
    )
    .bind(library_type)
    .bind(size)
    .bind(mtime)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
