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
         WHERE l.type = ?1 AND mi.device_id = ?2 AND mi.inode = ?3 \
           AND mi.missing_since IS NOT NULL",
    )
    .bind(library_type)
    .bind(device_id)
    .bind(inode)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// All missing rows in other same-type libraries, loaded once per scan so a
/// first scan with no missing rows does not issue one query per new file.
pub async fn find_missing_relink_candidates_for_type(
    pool: &SqlitePool,
    library_type: &str,
    exclude_library_id: &LibraryId,
) -> Result<Vec<RelinkCandidate>, ModelError> {
    sqlx::query_as::<_, RelinkCandidate>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, mi.missing_since, \
                mi.season_id, mi.episode_number, mi.device_id, mi.inode \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE l.type = ?1 AND mi.library_id != ?2 AND mi.missing_since IS NOT NULL",
    )
    .bind(library_type)
    .bind(exclude_library_id)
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
