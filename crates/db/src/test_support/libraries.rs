use super::*;

/// The single source of truth for creating a library in tests: a new required
/// `NewLibrary` field only changes this function.
pub async fn seed_library(
    handle: &crate::write_actor::WriteActorHandle,
    name: &str,
    r#type: LibraryType,
    path: &str,
) -> Library {
    let now = now_secs();
    let id = LibraryId::new();
    let columns = vec![
        "id",
        "name",
        "type",
        "path",
        "trickplay_enabled",
        "created_at",
        "updated_at",
    ];
    let values = vec![
        crate::write_actor::SqlValue::text(id.to_string()),
        crate::write_actor::SqlValue::text(name),
        crate::write_actor::SqlValue::text(r#type.as_str()),
        crate::write_actor::SqlValue::text(path),
        crate::write_actor::SqlValue::integer(1),
        crate::write_actor::SqlValue::integer(now),
        crate::write_actor::SqlValue::integer(now),
    ];
    // Omit `language`: pre-upgrade schemas in the migration test do not have
    // the column yet, and NULL is the inherited default anyway.
    handle
        .insert(
            crate::write_actor::WritePriority::Low,
            crate::write_actor::TableName::Libraries,
            columns,
            values,
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
        .expect("seed_library: insert must succeed");
    Library {
        id,
        name: name.to_owned(),
        r#type,
        path: path.to_owned(),
        trickplay_enabled: true,
        language: None,
        last_scan_at: None,
        scan_status: crate::models::library::ScanStatus::Idle,
        enrichment_status: crate::models::library::PipelineStatus::Idle,
        enrichment_done: 0,
        enrichment_total: 0,
        enrichment_failed: 0,
        enrichment_episodes_written: 0,
        probe_status: crate::models::library::PipelineStatus::Idle,
        probe_done: 0,
        probe_total: 0,
        probe_failed: 0,
        created_at: now,
        updated_at: now,
    }
}

/// A Movie library rooted at a temp dir the caller owns, so the scanner and path
/// validation have a real path on disk to work with.
pub async fn seed_movie_library(
    handle: &crate::write_actor::WriteActorHandle,
    name: &str,
    dir: &tempfile::TempDir,
) -> Library {
    seed_library(
        handle,
        name,
        LibraryType::Movie,
        &dir.path().to_string_lossy(),
    )
    .await
}
