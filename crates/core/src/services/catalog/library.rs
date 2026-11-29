//! Library service — library CRUD, list/detail with item counts, and media
//! folder detection for onboarding.

use crate::parental::ContentRestriction;
use crate::scanner::matching_extensions;
use crate::services::{access, CacheCleaner, ServiceError};
use crate::{ItemId, LibraryId, UserId};
use mariner_db::models::download;
use mariner_db::models::library;
use mariner_db::models::media_item;
use mariner_db::models::{Library, LibraryType, ModelError, NewLibrary};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A media folder discovered on the server filesystem during setup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedFolder {
    /// Absolute path of the folder.
    pub path: String,
    /// Guessed library type from the folder name (Movie/Tv/Music/Other).
    pub r#type: LibraryType,
    /// Sum of sizes of files matching the type's extensions (bytes).
    pub size_bytes: i64,
    /// Number of files matching the type's extensions (capped).
    pub item_count: i64,
}

/// A library paired with the number of media items it contains.
#[derive(Debug, Clone)]
pub struct LibraryWithCount {
    /// The library row.
    pub library: Library,
    /// Number of media items in the library.
    pub item_count: i64,
}

/// Cache of the folder probe — probing walks large trees, so it only runs
/// once per TTL window.
struct DetectedFoldersCache {
    at: i64,
    folders: Vec<DetectedFolder>,
}

/// Cohesive parameter object for [`LibraryService::update`].
#[derive(Debug, Clone)]
pub struct UpdateLibraryParams {
    pub id: LibraryId,
    /// `None` keeps the current name.
    pub name: Option<String>,
    /// `None` keeps the current type.
    pub r#type: Option<LibraryType>,
    /// `None` keeps the current path.
    pub path: Option<String>,
    /// Per-library trickplay toggle; `None` keeps the current value.
    pub trickplay_enabled: Option<bool>,
}

/// Library capability: list, fetch, create, update and delete libraries,
/// each with its item count, plus media-folder detection for onboarding.
#[derive(Clone)]
pub struct LibraryService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    /// Server-owned per-item caches (downloads, subtitles, trickplay) removed
    /// when the library's items disappear. Wired from the binary; an unset
    /// `None` still deletes the library + item DB rows but skips the per-item
    /// cache-file cleanup.
    cache_cleaner: Option<CacheCleaner>,
    detect_cache: Arc<std::sync::Mutex<Option<DetectedFoldersCache>>>,
}

impl LibraryService {
    /// Create a library service backed by the given pool.
    ///
    /// Call [`Self::with_write_actor`] before any write operation.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            cache_cleaner: None,
            detect_cache: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    /// Attach the shared cache cleaner so deleting a library also removes its
    /// items' server-owned cache files (downloads, subtitles, trickplay).
    pub fn with_cache_cleaner(mut self, cleaner: CacheCleaner) -> Self {
        self.cache_cleaner = Some(cleaner);
        self
    }

    /// Attach a WriteActor handle — all writes route through the actor.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Startup reconciliation (scan-pipeline-status Step 2): a server restart
    /// cannot have a live background run (pools are fresh, run_active=false),
    /// so any persisted `enrichment_status`/`probe_status` of `'running'` is a
    /// crash leftover. Reset both to `'idle'` so the next scan takes the
    /// catch-up full enrichment pass, retrying whatever was left unenriched.
    /// Called once at boot, immediately after the WriteActor is spawned.
    /// Returns the number of rows whose pipeline status was reset, so the
    /// binary's startup reconciliation report can account for it.
    pub async fn reset_crash_leftover_pipeline_statuses(&self) -> Result<u64, ServiceError> {
        use mariner_db::write_actor::{SqlValue, TableName, WritePriority};
        let wa = self
            .write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)?;
        let enrichment = wa
            .update(
                WritePriority::Low,
                TableName::Libraries,
                vec!["enrichment_status"],
                vec![SqlValue::text("idle")],
                vec!["enrichment_status"],
                vec![SqlValue::text("running")],
            )
            .await
            .map_err(|e| ServiceError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let probe = wa
            .update(
                WritePriority::Low,
                TableName::Libraries,
                vec!["probe_status"],
                vec![SqlValue::text("idle")],
                vec!["probe_status"],
                vec![SqlValue::text("running")],
            )
            .await
            .map_err(|e| ServiceError::Repository(ModelError::DatabaseError(e.to_string())))?;
        Ok(enrichment + probe)
    }

    /// Return all libraries ordered by name, each with its item count, filtered
    /// to what the viewer may access. Admins see every library;
    /// standard users see only their granted libraries.
    pub async fn list_all(
        &self,
        is_admin: bool,
        viewer: &UserId,
    ) -> Result<Vec<LibraryWithCount>, ServiceError> {
        let libraries = library::find_all(&self.pool).await?;
        let allowed: Option<HashSet<LibraryId>> = if is_admin {
            None
        } else {
            Some(access::granted_library_ids(&self.pool, viewer).await?)
        };

        let libraries: Vec<_> = libraries
            .into_iter()
            .filter(|l| match &allowed {
                None => true,
                Some(allowed) => allowed.contains(&l.id),
            })
            .collect();
        let ids: Vec<LibraryId> = libraries.iter().map(|l| l.id.clone()).collect();
        let counts = media_item::counts_by_library_ids(&self.pool, &ids).await?;

        Ok(libraries
            .into_iter()
            .map(|library| LibraryWithCount {
                item_count: counts.get(&library.id).copied().unwrap_or(0),
                library,
            })
            .collect())
    }

    /// All libraries with item counts, unrestricted. Used by a server-wide
    /// guest share token, whose scope IS the grant set. Never call this on an
    /// authenticated path — those go through [`Self::list_all`].
    pub async fn list_all_unrestricted(&self) -> Result<Vec<LibraryWithCount>, ServiceError> {
        let libraries = library::find_all(&self.pool).await?;
        let ids: Vec<LibraryId> = libraries.iter().map(|l| l.id.clone()).collect();
        let counts = media_item::counts_by_library_ids(&self.pool, &ids).await?;
        Ok(libraries
            .into_iter()
            .map(|library| LibraryWithCount {
                item_count: counts.get(&library.id).copied().unwrap_or(0),
                library,
            })
            .collect())
    }

    /// Whether `user_id` may access `library_id`.
    /// Admins always may; standard users need an explicit grant.
    pub async fn can_access(
        &self,
        is_admin: bool,
        user_id: &UserId,
        library_id: &LibraryId,
    ) -> Result<bool, ServiceError> {
        access::can_access_library(&self.pool, is_admin, user_id, library_id).await
    }

    /// The libraries `user_id` may access: `None` for admins (unrestricted),
    /// else the granted set. Shared by the cross-library metadata
    /// surfaces (search, genres, people, shows) to scope their queries.
    pub async fn accessible_library_ids(
        &self,
        is_admin: bool,
        user_id: &UserId,
    ) -> Result<Option<Vec<LibraryId>>, ServiceError> {
        if is_admin {
            return Ok(None);
        }
        let granted = access::granted_library_ids(&self.pool, user_id).await?;
        Ok(Some(granted.into_iter().collect()))
    }

    /// Fetch a single library with its item count.
    pub async fn get_by_id(
        &self,
        id: LibraryId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<LibraryWithCount, ServiceError> {
        let library = library::find_by_id(&self.pool, id.clone()).await?;
        let item_count = media_item::count_by_library_id(&self.pool, id, restriction).await?;
        Ok(LibraryWithCount {
            library,
            item_count,
        })
    }

    /// Fetch a single library row by id — no item count, no content
    /// restriction. Handlers that only need the row (type checks, 404
    /// resolution) use this instead of touching the repository directly.
    pub async fn find_by_id(&self, id: LibraryId) -> Result<Library, ServiceError> {
        Ok(library::find_by_id(&self.pool, id).await?)
    }

    /// Create a library.
    ///
    /// The path must be non-empty and an existing directory — validating at
    /// form time means a typo surfaces immediately, not as a scan failure
    /// later (the scanner re-validates at scan time for defense in depth).
    pub async fn create(
        &self,
        name: String,
        r#type: LibraryType,
        path: String,
    ) -> Result<LibraryWithCount, ServiceError> {
        let path = path.trim().to_owned();
        validate_library_path(&path)?;

        let now = crate::util::now_secs()?;
        let library = library::insert(
            self.write_actor
                .as_ref()
                .ok_or(ServiceError::WriteActorNotConfigured)?,
            &NewLibrary {
                name,
                r#type,
                path,
                trickplay_enabled: true,
                created_at: now,
                updated_at: now,
            },
        )
        .await?;

        Ok(LibraryWithCount {
            library,
            item_count: 0,
        })
    }

    /// Update a library's name, type and/or path.
    ///
    /// Fields not provided keep their current values. The **path-lock rule**:
    /// a path may be set or changed only when the current path is unset
    /// (pre-1.0 backfill) or the library has no items — otherwise 409,
    /// pointing at the planned move/migrate feature.
    pub async fn update(
        &self,
        params: UpdateLibraryParams,
    ) -> Result<LibraryWithCount, ServiceError> {
        let UpdateLibraryParams {
            id,
            name,
            r#type,
            path,
            trickplay_enabled,
        } = params;
        let current = self.get_by_id(id.clone(), None).await?;

        let new_path = match path {
            Some(p) => {
                let p = p.trim().to_owned();
                if p.is_empty() {
                    return Err(ServiceError::LibraryPathInvalid {
                        path: p,
                        reason: "path is required".into(),
                    });
                }
                validate_library_path(&p)?;
                if current.library.path != p
                    && !current.library.path.is_empty()
                    && current.item_count > 0
                {
                    return Err(ServiceError::LibraryPathLocked {
                        item_count: current.item_count,
                    });
                }
                Some(p)
            }
            None => None,
        };

        let library = library::update(
            &self.pool,
            self.write_actor
                .as_ref()
                .ok_or(ServiceError::WriteActorNotConfigured)?,
            &library::UpdateLibrary {
                id,
                name: name.unwrap_or(current.library.name),
                r#type: r#type.unwrap_or(current.library.r#type),
                path: new_path,
                trickplay_enabled,
            },
        )
        .await?;

        Ok(LibraryWithCount {
            item_count: current.item_count,
            library,
        })
    }

    /// Delete a library and all of its database rows plus its items' server-owned
    /// cache files (media files on disk are never touched). The item rows are
    /// cascaded away atomically by `library::delete_cascade` (see it for the
    /// FK-order transaction); the cache files are collected BEFORE the cascade
    /// drops the rows we enumerate them from, then removed by a background task.
    pub async fn delete(&self, id: LibraryId) -> Result<(), ServiceError> {
        // 404 before touching anything if the library does not exist.
        let _ = library::find_by_id(&self.pool, id.clone()).await?;

        // Collect the item ids and their download files first — the DB rows we
        // need to list them vanish once the cascade runs.
        let cleaner = self.cache_cleaner.as_ref();
        let mut paths: Vec<PathBuf> = Vec::new();
        if let Some(cleaner) = cleaner {
            let items = media_item::find_by_library_id(&self.pool, id.clone()).await?;
            let item_ids: Vec<ItemId> = items.iter().map(|i| i.id.clone()).collect();
            let downloads = download::find_by_item_ids(&self.pool, &item_ids).await?;

            let mut by_item: HashMap<ItemId, Vec<download::Download>> = HashMap::new();
            for d in downloads {
                by_item.entry(d.media_item_id.clone()).or_default().push(d);
            }
            for item_id in &item_ids {
                let dl = by_item.get(item_id).map_or(&[][..], |v| v.as_slice());
                paths.extend(cleaner.item_paths(item_id, dl));
            }
        }

        // Single FK-order transaction drops the library and every dependent
        // row. Cache files are then removed in a background task.
        library::delete_cascade(
            self.write_actor
                .as_ref()
                .ok_or(ServiceError::WriteActorNotConfigured)?,
            id,
        )
        .await?;
        if let Some(cleaner) = cleaner {
            cleaner.spawn_cleanup(paths);
        }
        Ok(())
    }

    /// Probe common media folders on the server for the setup/onboarding UI.
    ///
    /// The probe walks at most two directory levels per candidate and caps the
    /// file count, so it stays bounded even on large trees; results are cached
    /// for five minutes. A folder is included even when no matching files are
    /// found yet — an empty-but-plausible folder is still a useful suggestion.
    pub async fn detect_folders(&self) -> Result<Vec<DetectedFolder>, ServiceError> {
        const CACHE_TTL_SECS: i64 = 300;

        {
            let cache = self.detect_cache.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(cached) = cache.as_ref() {
                if crate::util::now_secs().is_ok_and(|now| now - cached.at < CACHE_TTL_SECS) {
                    return Ok(cached.folders.clone());
                }
            }
        }

        let folders = probe_media_folders(&candidate_media_roots()).await?;
        let now = crate::util::now_secs()?;
        *self.detect_cache.lock().unwrap_or_else(|p| p.into_inner()) = Some(DetectedFoldersCache {
            at: now,
            folders: folders.clone(),
        });
        Ok(folders)
    }

    /// Detect folders for the library form: when the admin has typed a folder
    /// path, probe **that** folder's subdirectories so the suggestions follow
    /// the entered location (`/zalat` shows folders under `/zalat`, never the
    /// `/media` defaults). Falls back to [`detect_folders`] when the path is
    /// empty or does not exist on disk yet.
    pub async fn detect_folders_for(
        &self,
        path: Option<&str>,
    ) -> Result<Vec<DetectedFolder>, ServiceError> {
        let path = path.map(str::trim).filter(|p| !p.is_empty());
        match path {
            Some(p) if PathBuf::from(p).is_dir() => probe_media_folders(&[PathBuf::from(p)]).await,
            _ => self.detect_folders().await,
        }
    }
}

/// Validate a library root path: non-empty and an existing directory.
fn validate_library_path(path: &str) -> Result<(), ServiceError> {
    if path.is_empty() {
        return Err(ServiceError::LibraryPathInvalid {
            path: path.to_owned(),
            reason: "path is required".into(),
        });
    }
    let path_buf = PathBuf::from(path);
    if !path_buf.is_dir() {
        let reason = if path_buf.exists() {
            "not a directory".to_owned()
        } else {
            "does not exist".to_owned()
        };
        return Err(ServiceError::LibraryPathInvalid {
            path: path.to_owned(),
            reason,
        });
    }
    Ok(())
}

/// Maximum number of files counted per candidate folder by the probe.
const PROBE_FILE_CAP: i64 = 10_000;
/// Maximum directory depth walked per candidate folder (root counts as 0).
const PROBE_MAX_DEPTH: usize = 2;

/// Guess the library type from a folder name — the user can correct the guess
/// in the form; it never drives metadata providers directly. Also used by the
/// startup config import.
pub fn guess_library_type(dir_name: &str) -> LibraryType {
    let lower = dir_name.to_lowercase();
    if lower.contains("movie") || lower.contains("film") {
        LibraryType::Movie
    } else if lower.contains("tv") || lower.contains("series") || lower.contains("show") {
        LibraryType::Tv
    } else if lower.contains("music") || lower.contains("audio") {
        LibraryType::Music
    } else {
        LibraryType::Other
    }
}

/// Candidate roots to probe for media folders. Only the ones that exist on
/// disk contribute; missing roots are skipped by the read_dir failure path.
fn candidate_media_roots() -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("/media"),
        PathBuf::from("/mnt"),
        PathBuf::from("/srv/media"),
    ];
    if let Ok(home) = std::env::var("HOME") {
        roots.extend([
            PathBuf::from(&home).join("Videos"),
            PathBuf::from(&home).join("Movies"),
            PathBuf::from(&home).join("Media"),
        ]);
    }
    roots
}

/// Walk a folder (bounded depth + file cap) counting files matching the given
/// extensions and summing their sizes. Returns (count, size_bytes).
async fn count_matching_files(dir: &Path, extensions: &[&str]) -> (i64, i64) {
    let mut count = 0i64;
    let mut size = 0i64;
    let mut stack = vec![(dir.to_path_buf(), 0usize)];

    while let Some((current, depth)) = stack.pop() {
        if depth > PROBE_MAX_DEPTH || count >= PROBE_FILE_CAP {
            continue;
        }
        let mut entries = match tokio::fs::read_dir(&current).await {
            Ok(entries) => entries,
            // Unreadable directory — count nothing, do not abort the probe.
            Err(_) => continue,
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            if count >= PROBE_FILE_CAP {
                break;
            }
            // Hidden files/directories are skipped, matching the scanner.
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let file_type = match entry.file_type().await {
                Ok(ft) => ft,
                Err(_) => continue,
            };
            if file_type.is_dir() {
                stack.push((entry.path(), depth + 1));
            } else if file_type.is_file() {
                let path = entry.path();
                let matches = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| extensions.contains(&e.to_lowercase().as_str()));
                if matches {
                    count += 1;
                    if let Ok(metadata) = entry.metadata().await {
                        size += metadata.len() as i64;
                    }
                }
            }
        }
    }

    (count, size)
}

/// Probe the given roots for media folders.
///
/// One level of subdirectories under each existing root is classified; folders
/// are returned sorted by size, largest first. Tests pass temp dirs directly;
/// the service uses [`candidate_media_roots`].
async fn probe_media_folders(roots: &[PathBuf]) -> Result<Vec<DetectedFolder>, ServiceError> {
    let mut folders = Vec::new();

    for root in roots {
        let mut entries = match tokio::fs::read_dir(root).await {
            Ok(entries) => entries,
            // Missing/unreadable root — skip.
            Err(_) => continue,
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let file_type = match entry.file_type().await {
                Ok(ft) => ft,
                Err(_) => continue,
            };
            if !file_type.is_dir() {
                continue;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let r#type = guess_library_type(&name);
            let extensions = matching_extensions(r#type);
            let (item_count, size_bytes) = count_matching_files(&path, extensions).await;
            folders.push(DetectedFolder {
                path: path.to_string_lossy().into_owned(),
                r#type,
                size_bytes,
                item_count,
            });
        }
    }

    folders.sort_by_key(|b| std::cmp::Reverse(b.size_bytes));
    Ok(folders)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use mariner_db::models::{ModelError, NewMediaItem};
    use std::fs;

    fn now() -> i64 {
        test_support::now_secs()
    }

    /// Seed a media item into a library so the path-lock rule engages.
    async fn seed_item(handle: &WriteActorHandle, library_id: &LibraryId) {
        let t = now();
        media_item::insert(
            handle,
            &NewMediaItem::builder()
                .library_id(library_id.clone())
                .path("/media/items/movie.mkv".to_owned())
                .size(1_000_000)
                .mtime(t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("seed item");
    }

    #[tokio::test]
    async fn create_requires_an_existing_directory() {
        let db = test_support::test_db().await;
        let svc = LibraryService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let err = svc
            .create(
                "Movies".into(),
                LibraryType::Movie,
                "/nonexistent/path".into(),
            )
            .await
            .expect_err("missing path should be rejected");
        assert!(
            matches!(&err, ServiceError::LibraryPathInvalid { reason, .. } if reason == "does not exist"),
            "got: {err}"
        );

        let err = svc
            .create("Movies".into(), LibraryType::Movie, String::new())
            .await
            .expect_err("empty path should be rejected");
        assert!(
            matches!(&err, ServiceError::LibraryPathInvalid { reason, .. } if reason == "path is required"),
            "got: {err}"
        );

        let dir = tempfile::tempdir().expect("temp dir");
        let created = svc
            .create(
                "Movies".into(),
                LibraryType::Movie,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("valid directory should create");
        assert_eq!(created.library.name, "Movies");
        assert_eq!(created.library.path, dir.path().to_string_lossy());
        assert_eq!(created.item_count, 0);
        assert_eq!(created.library.last_scan_at, None);
    }

    #[tokio::test]
    async fn create_rejects_duplicate_names() {
        let db = test_support::test_db().await;
        let svc = LibraryService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let dir = tempfile::tempdir().expect("temp dir");

        svc.create(
            "Movies".into(),
            LibraryType::Movie,
            dir.path().to_string_lossy().into_owned(),
        )
        .await
        .expect("first create");

        let err = svc
            .create(
                "Movies".into(),
                LibraryType::Movie,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect_err("duplicate name");
        assert!(
            matches!(&err, ServiceError::Repository(ModelError::DuplicateLibrary(name)) if name == "Movies"),
            "got: {err}"
        );
    }

    #[tokio::test]
    async fn update_changes_name_type_and_keeps_path_when_absent() {
        let db = test_support::test_db().await;
        let svc = LibraryService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let dir = tempfile::tempdir().expect("temp dir");
        let created = svc
            .create(
                "Movies".into(),
                LibraryType::Movie,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("create");

        let updated = svc
            .update(super::UpdateLibraryParams {
                id: created.library.id.clone(),
                name: Some("Films".into()),
                r#type: Some(LibraryType::Tv),
                path: None,
                trickplay_enabled: None,
            })
            .await
            .expect("update");
        assert_eq!(updated.library.name, "Films");
        assert_eq!(updated.library.r#type, LibraryType::Tv, "");
        assert_eq!(updated.library.path, created.library.path);
    }

    #[tokio::test]
    async fn update_path_is_locked_once_items_exist() {
        let db = test_support::test_db().await;
        let svc = LibraryService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let dir = tempfile::tempdir().expect("temp dir");
        let created = svc
            .create(
                "Movies".into(),
                LibraryType::Movie,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("create");
        seed_item(&db.handle, &created.library.id).await;

        let other = tempfile::tempdir().expect("other temp dir");
        let err = svc
            .update(super::UpdateLibraryParams {
                id: created.library.id.clone(),
                name: None,
                r#type: None,
                path: Some(other.path().to_string_lossy().into_owned()),
                trickplay_enabled: None,
            })
            .await
            .expect_err("path must be locked");
        assert!(
            matches!(&err, ServiceError::LibraryPathLocked { item_count: 1 }),
            "got: {err}"
        );
    }

    #[tokio::test]
    async fn update_path_allows_backfill_when_current_path_is_empty() {
        let db = test_support::test_db().await;
        let svc = LibraryService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        // Pre-1.0 style row: empty path, but items already present.
        let lib = test_support::seed_library(&db.handle, "Legacy", LibraryType::Movie, "").await;
        seed_item(&db.handle, &lib.id).await;

        let dir = tempfile::tempdir().expect("temp dir");
        let updated = svc
            .update(super::UpdateLibraryParams {
                id: lib.id,
                name: None,
                r#type: None,
                path: Some(dir.path().to_string_lossy().into_owned()),
                trickplay_enabled: None,
            })
            .await
            .expect("backfill path is allowed");
        assert_eq!(updated.library.path, dir.path().to_string_lossy());
    }

    #[tokio::test]
    async fn update_missing_library_returns_not_found() {
        let pool = test_support::test_pool().await;
        let svc = LibraryService::new(pool);

        let err = svc
            .update(super::UpdateLibraryParams {
                id: LibraryId::new(),
                name: None,
                r#type: None,
                path: None,
                trickplay_enabled: None,
            })
            .await
            .expect_err("missing library");
        assert!(matches!(
            &err,
            ServiceError::Repository(ModelError::LibraryNotFound(_))
        ));
    }

    #[tokio::test]
    async fn delete_removes_library_and_its_items() {
        let db = test_support::test_db().await;
        let svc = LibraryService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let dir = tempfile::tempdir().expect("temp dir");
        let created = svc
            .create(
                "Movies".into(),
                LibraryType::Movie,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("create");
        seed_item(&db.handle, &created.library.id).await;

        svc.delete(created.library.id.clone())
            .await
            .expect("delete");

        let err = svc
            .get_by_id(created.library.id.clone(), None)
            .await
            .expect_err("library gone");
        assert!(matches!(
            &err,
            ServiceError::Repository(ModelError::LibraryNotFound(_))
        ));

        let items: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM media_items")
            .fetch_one(&db.pool)
            .await
            .expect("count");
        assert_eq!(items.0, 0, "items must be deleted with the library");
    }

    #[tokio::test]
    async fn delete_missing_library_returns_not_found() {
        let pool = test_support::test_pool().await;
        let svc = LibraryService::new(pool);

        let err = svc
            .delete(LibraryId::new())
            .await
            .expect_err("missing library");
        assert!(matches!(
            &err,
            ServiceError::Repository(ModelError::LibraryNotFound(_))
        ));
    }

    #[tokio::test]
    async fn media_file_on_disk_is_untouched_by_delete() {
        let db = test_support::test_db().await;
        let svc = LibraryService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let dir = tempfile::tempdir().expect("temp dir");
        let media_file = dir.path().join("movie.mkv");
        fs::write(&media_file, b"content").expect("write media file");

        let created = svc
            .create(
                "Movies".into(),
                LibraryType::Movie,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("create");
        svc.delete(created.library.id).await.expect("delete");

        assert!(media_file.exists(), "media files are never deleted");
    }

    // ── Folder detection ────────────────────────────────────────────────────

    #[test]
    fn guess_library_type_from_folder_name() {
        assert_eq!(guess_library_type("Movies"), LibraryType::Movie, "");
        assert_eq!(guess_library_type("films"), LibraryType::Movie, "");
        assert_eq!(guess_library_type("TV Shows"), LibraryType::Tv, "");
        assert_eq!(guess_library_type("series"), LibraryType::Tv, "");
        assert_eq!(guess_library_type("Music"), LibraryType::Music, "");
        assert_eq!(guess_library_type("Home Videos"), LibraryType::Other, "");
    }

    #[tokio::test]
    async fn count_matching_files_respects_extensions_and_depth() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::create_dir(dir.path().join("nested")).expect("create nested");
        fs::create_dir(dir.path().join("nested/deep")).expect("create deep");
        fs::create_dir(dir.path().join(".hidden")).expect("create hidden");
        fs::write(dir.path().join("a.mp4"), b"x").expect("write");
        fs::write(dir.path().join("b.mp3"), b"x").expect("write"); // not a video
        fs::write(dir.path().join("nested/c.mkv"), b"x").expect("write");
        fs::write(dir.path().join("nested/deep/d.mkv"), b"x").expect("write");
        fs::write(dir.path().join(".hidden/e.mp4"), b"x").expect("write"); // hidden → skipped

        let extensions = matching_extensions(LibraryType::Movie);
        let (count, size) = count_matching_files(dir.path(), extensions).await;

        // a.mp4 + nested/c.mkv + nested/deep/d.mkv = 3; b.mp3 and hidden skipped.
        assert_eq!(count, 3, "only video extensions within depth 2 count");
        assert_eq!(size, 3, "each file is one byte");
    }

    #[tokio::test]
    async fn probe_media_folders_detects_and_sorts_by_size() {
        let root = tempfile::tempdir().expect("temp dir");
        let movies = root.path().join("Movies");
        let music = root.path().join("Music");
        fs::create_dir(&movies).expect("create movies");
        fs::create_dir(&music).expect("create music");
        fs::write(movies.join("big.mkv"), vec![0u8; 100]).expect("write");
        fs::write(music.join("track.flac"), vec![0u8; 10]).expect("write");
        // A file directly under the root is not a folder — skipped.
        fs::write(root.path().join("loose.mp4"), b"x").expect("write");

        let folders = probe_media_folders(&[root.path().to_path_buf()])
            .await
            .expect("probe");

        assert_eq!(folders.len(), 2);
        assert_eq!(folders[0].path, movies.to_string_lossy(), "largest first");
        assert_eq!(folders[0].r#type, LibraryType::Movie, "");
        assert_eq!(folders[0].item_count, 1);
        assert_eq!(folders[0].size_bytes, 100);
        assert_eq!(folders[1].r#type, LibraryType::Music, "");
        assert_eq!(folders[1].item_count, 1);
        assert_eq!(folders[1].size_bytes, 10);
    }

    #[tokio::test]
    async fn probe_media_folders_skips_missing_roots() {
        let missing = PathBuf::from("/nonexistent/mariner-probe-root");
        let folders = probe_media_folders(&[missing])
            .await
            .expect("probe with missing root");
        assert!(folders.is_empty());
    }
}
