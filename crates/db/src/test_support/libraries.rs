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
