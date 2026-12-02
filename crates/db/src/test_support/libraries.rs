use super::*;

/// Seed a library with defaults for every non-essential field.
///
/// This is the single source of truth for creating a library in tests. When
/// `NewLibrary` gains a required field, only this function changes — no test
/// call site needs updating.
pub async fn seed_library(
    handle: &crate::write_actor::WriteActorHandle,
    name: &str,
    r#type: LibraryType,
    path: &str,
) -> Library {
    let now = now_secs();
    library::insert(
        handle,
        &NewLibrary {
            name: name.to_owned(),
            r#type,
            path: path.to_owned(),
            trickplay_enabled: true,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_library: insert must succeed")
}

/// Seed a Movie library whose root path is a temporary directory on disk.
///
/// The caller provides the temp dir (and owns its lifetime); the library row
/// points at it. This covers the most common test pattern: "I need a library
/// with a real path on disk so the scanner / path validation can run."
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
