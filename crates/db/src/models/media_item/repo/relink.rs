use super::*;

/// Candidate rows for a rename/move relink by strong filesystem identity,
/// across every library of the same type.
pub async fn find_relink_candidates_by_inode(
    pool: &SqlitePool,
    library_type: &str,
    device_id: i64,
    inode: i64,
) -> Result<Vec<RelinkCandidate>, ModelError> {
    sqlx::query_as!(
        RelinkCandidate,
        "SELECT mi.id AS \"id!: ItemId\", \
                mi.library_id AS \"library_id!: LibraryId\", \
                mi.path AS \"path!: String\", \
                mi.size AS \"size!: i64\", \
                mi.mtime AS \"mtime!: i64\", \
                mi.missing_since AS \"missing_since?: i64\", \
                mi.season_id AS \"season_id?: SeasonId\", \
                mi.episode_number AS \"episode_number?: i64\", \
                mi.device_id AS \"device_id?: i64\", \
                mi.inode AS \"inode?: i64\" \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE l.type = ?1 AND mi.device_id = ?2 AND mi.inode = ?3 \
           AND mi.missing_since IS NOT NULL",
        library_type,
        device_id,
        inode
    )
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
    sqlx::query_as!(
        RelinkCandidate,
        "SELECT mi.id AS \"id!: ItemId\", \
                mi.library_id AS \"library_id!: LibraryId\", \
                mi.path AS \"path!: String\", \
                mi.size AS \"size!: i64\", \
                mi.mtime AS \"mtime!: i64\", \
                mi.missing_since AS \"missing_since?: i64\", \
                mi.season_id AS \"season_id?: SeasonId\", \
                mi.episode_number AS \"episode_number?: i64\", \
                mi.device_id AS \"device_id?: i64\", \
                mi.inode AS \"inode?: i64\" \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE l.type = ?1 AND mi.library_id != ?2 AND mi.missing_since IS NOT NULL",
        library_type,
        exclude_library_id
    )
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
    struct PresentItemSlotRow {
        id: ItemId,
        path: String,
    }

    let row = sqlx::query_as!(
        PresentItemSlotRow,
        "SELECT id AS \"id!: ItemId\", path AS \"path!: String\" FROM media_items \
          WHERE season_id = ?1 AND episode_number = ?2 AND missing_since IS NULL LIMIT 1",
        season_id,
        episode_number
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.map(|row| (row.id, row.path)))
}
