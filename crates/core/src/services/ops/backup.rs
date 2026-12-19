//! Backup service: snapshot, list, delete, download, restore.
//!
//! Snapshots use rusqlite's online-backup API, the only safe way to copy a live
//! SQLite DB while the WriteActor may hold a write lock; restore is a full-DB
//! rollback applied at next boot via a marker file.

use crate::services::ServiceError;
use crate::{BackupId, UserId};
use mariner_db::models::backup::{self, Backup};
use mariner_db::models::error::ModelError;
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};

use super::backup_scrub::scrub_backup_secrets;
use thiserror::Error;

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum BackupError {
    #[error(transparent)]
    Repository(#[from] ModelError),

    #[error("backup operation failed: {0}")]
    RestoreFailed(String),

    #[error("write actor is not configured")]
    WriteActorNotConfigured,

    #[error("invalid backup path: {0}")]
    InvalidPath(String),
}

impl From<rusqlite::Error> for BackupError {
    fn from(e: rusqlite::Error) -> Self {
        BackupError::RestoreFailed(e.to_string())
    }
}

impl From<std::io::Error> for BackupError {
    fn from(e: std::io::Error) -> Self {
        BackupError::RestoreFailed(e.to_string())
    }
}

impl From<ServiceError> for BackupError {
    fn from(e: ServiceError) -> Self {
        match e {
            ServiceError::Repository(inner) => BackupError::Repository(inner),
            other => BackupError::RestoreFailed(other.to_string()),
        }
    }
}

/// Result of a restore request; the UI shows the restart banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreAccepted {
    pub restart_required: bool,
}

#[derive(Clone)]
pub struct BackupService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    db_path: PathBuf,
    backups_dir: PathBuf,
    /// Server display name, baked into backup file names for readable dirs.
    server_name: String,
    events: Option<crate::events::EventBus>,
}

impl BackupService {
    pub fn new(
        pool: SqlitePool,
        db_path: PathBuf,
        backups_dir: PathBuf,
        server_name: String,
    ) -> Self {
        Self {
            pool,
            write_actor: None,
            db_path,
            backups_dir,
            server_name,
            events: None,
        }
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    pub fn with_events(mut self, events: crate::events::EventBus) -> Self {
        self.events = Some(events);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, BackupError> {
        self.write_actor
            .as_ref()
            .ok_or(BackupError::WriteActorNotConfigured)
    }

    /// The backups directory; created on first use.
    pub fn backups_dir(&self) -> &Path {
        &self.backups_dir
    }

    /// Snapshot the live DB into `backups_dir` and record the row.
    pub async fn create(&self, admin_id: UserId) -> Result<Backup, BackupError> {
        let id = BackupId::new();
        let now = crate::util::now_secs()?;
        // Human-readable name; a same-second create gets a suffix, so two
        // backups never overwrite.
        let stamp = crate::util::format_utc_timestamp(now);
        let server = sanitize_file_part(&self.server_name);
        let base_name = format!("{server}_{stamp}_mariner_backup.db");
        let db_path = self.db_path.clone();
        let backups_dir = self.backups_dir.clone();
        let dest_for_task = backups_dir.join(&base_name);

        // Resolve the creator before the fs work so a deleted admin surfaces as
        // a plain error.
        let creator = mariner_db::models::user::find_by_id(&self.pool, admin_id.clone())
            .await
            .map(|u| u.username)?;

        // Persist the canonical absolute path; a relative `backups_dir` would
        // break delete/restore/download if the process CWD changed.
        let (size_bytes, file_path) =
            tokio::task::spawn_blocking(move || -> Result<(i64, String), BackupError> {
                ensure_private_dir(&backups_dir)?;
                let mut dest = dest_for_task;
                let mut attempt = 1u32;
                while dest.exists() {
                    dest = backups_dir.join(format!("{base_name}_{}", attempt + 1));
                    attempt += 1;
                }
                let result = (|| -> Result<(i64, String), BackupError> {
                    backup_db_to(&db_path, &dest)?;
                    scrub_backup_secrets(&dest)?;
                    set_private_file_permissions(&dest)?;
                    let size = std::fs::metadata(&dest)
                        .map(|m| m.len() as i64)
                        .map_err(BackupError::from)?;
                    let canonical = std::fs::canonicalize(&dest).map_err(BackupError::from)?;
                    Ok((size, canonical.to_string_lossy().to_string()))
                })();
                if result.is_err() {
                    remove_snapshot_files(&dest);
                }
                result
            })
            .await
            .map_err(|e| BackupError::RestoreFailed(format!("backup task failed: {e}")))??;

        let backup = Backup {
            id: id.clone(),
            file_path,
            size_bytes,
            created_by: Some(creator),
            created_at: now,
        };
        backup::insert(self.wa()?, &backup).await?;

        if let Some(bus) = &self.events {
            bus.publish(&crate::events::BackupCreated {
                backup_id: id.to_string(),
                size_bytes,
            })
            .await;
        }

        Ok(backup)
    }

    /// Every backup, newest first.
    pub async fn list(&self) -> Result<Vec<Backup>, BackupError> {
        Ok(backup::find_all(&self.pool).await?)
    }

    pub async fn get(&self, id: BackupId) -> Result<Backup, BackupError> {
        Ok(backup::find_by_id(&self.pool, id).await?)
    }

    /// Resolve a stored backup path, refusing anything outside `backups_dir`
    /// (defense in depth against a tampered row).
    async fn contained_path(&self, file_path: &str) -> Result<PathBuf, BackupError> {
        let base = tokio::fs::canonicalize(&self.backups_dir)
            .await
            .map_err(|e| BackupError::RestoreFailed(format!("backups dir unavailable: {e}")))?;
        let candidate = PathBuf::from(file_path);
        if let Ok(resolved) = tokio::fs::canonicalize(&candidate).await {
            if !resolved.starts_with(&base) {
                return Err(BackupError::InvalidPath(file_path.to_owned()));
            }
            return Ok(resolved);
        }
        let file_name = candidate
            .file_name()
            .ok_or_else(|| BackupError::InvalidPath(file_path.to_owned()))?;
        let parent = candidate
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.backups_dir.clone());
        let parent = tokio::fs::canonicalize(&parent)
            .await
            .map_err(|e| BackupError::RestoreFailed(format!("backup dir unavailable: {e}")))?;
        if !parent.starts_with(&base) {
            return Err(BackupError::InvalidPath(file_path.to_owned()));
        }
        Ok(parent.join(file_name))
    }

    pub async fn delete(&self, id: BackupId) -> Result<(), BackupError> {
        let backup = backup::find_by_id(&self.pool, id.clone()).await?;
        let path = self.contained_path(&backup.file_path).await?;
        tokio::task::spawn_blocking(move || -> Result<(), BackupError> {
            if path.is_file() {
                std::fs::remove_file(&path)?;
            }
            Ok(())
        })
        .await
        .map_err(|e| BackupError::RestoreFailed(format!("delete task failed: {e}")))??;
        backup::delete(self.wa()?, id).await?;
        Ok(())
    }

    /// Absolute path to a backup file, used as the download attachment target.
    pub async fn file_path(&self, id: BackupId) -> Result<PathBuf, BackupError> {
        let backup = backup::find_by_id(&self.pool, id).await?;
        self.contained_path(&backup.file_path).await
    }

    /// Verify the backup and write a `restore.pending` marker; the boot hook applies it.
    pub async fn restore(&self, id: BackupId) -> Result<RestoreAccepted, BackupError> {
        let backup = backup::find_by_id(&self.pool, id.clone()).await?;
        let path = self.contained_path(&backup.file_path).await?;
        let marker = self.backups_dir.join("restore.pending");
        tokio::task::spawn_blocking(move || -> Result<(), BackupError> {
            if !path.is_file() {
                return Err(BackupError::RestoreFailed(format!(
                    "backup file missing on disk: {}",
                    path.display()
                )));
            }
            if !backup_is_valid(&path) {
                return Err(BackupError::RestoreFailed(format!(
                    "backup file is not a readable SQLite database: {}",
                    path.display()
                )));
            }
            let _ = std::fs::remove_file(&marker);
            // Marker holds the path then the id, needed for `backup.restored`.
            write_private_file(
                &marker,
                format!("{}\n{}\n", path.display(), backup.id).as_bytes(),
            )?;
            Ok(())
        })
        .await
        .map_err(|e| BackupError::RestoreFailed(format!("restore task failed: {e}")))??;
        Ok(RestoreAccepted {
            restart_required: true,
        })
    }
}

/// Create the backups directory with owner-only permissions where supported.
fn ensure_private_dir(path: &Path) -> Result<(), BackupError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path)?;
    }
    Ok(())
}

/// Restrict a backup file to its owner where supported.
fn set_private_file_permissions(path: &Path) -> Result<(), BackupError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// Write a small private state file (the restore marker) with owner-only access.
fn write_private_file(path: &Path, contents: &[u8]) -> Result<(), BackupError> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(contents)?;
        set_private_file_permissions(path)?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, contents)?;
    }
    Ok(())
}

/// Path of a SQLite sidecar (`-wal`, `-shm`, `-journal`) for a snapshot file.
fn snapshot_sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Remove a failed snapshot and any SQLite sidecar files it may have created.
fn remove_snapshot_files(path: &Path) {
    for candidate in [
        path.to_path_buf(),
        snapshot_sidecar(path, "-wal"),
        snapshot_sidecar(path, "-shm"),
        snapshot_sidecar(path, "-journal"),
    ] {
        let _ = std::fs::remove_file(candidate);
    }
}

/// Keep only filesystem-safe characters: a `/` or space would break the file
/// name or the download attachment header.
fn sanitize_file_part(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "mariner".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Snapshot via rusqlite's online-backup API; the 5s busy timeout keeps this
/// from blocking the WriteActor for long.
fn backup_db_to(db_path: &Path, dest: &Path) -> Result<(), BackupError> {
    use rusqlite::OpenFlags;
    let src = rusqlite::Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    src.busy_timeout(std::time::Duration::from_secs(5))?;
    let mut dst = rusqlite::Connection::open(dest)?;
    let backup = rusqlite::backup::Backup::new(&src, &mut dst)?;
    backup.run_to_completion(5, std::time::Duration::from_millis(100), None)?;
    Ok(())
}

/// True when `path` opens read-only, passes `PRAGMA quick_check`, and carries
/// Mariner's marker tables. A corrupt or foreign DB must never replace the live
/// one.
fn backup_is_valid(path: &Path) -> bool {
    use rusqlite::OpenFlags;
    let conn = match rusqlite::Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(c) => c,
        Err(_) => return false,
    };
    if !matches!(
        conn.query_row("PRAGMA quick_check", [], |row| row.get::<_, String>(0)),
        Ok(ref result) if result == "ok"
    ) {
        return false;
    }
    // The users table and migration ledger must exist, or this is a valid but
    // foreign database.
    let has_users: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'users'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false);
    let has_migrations: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false);
    has_users && has_migrations
}

/// Temporary sibling used by the atomic restore swap. It lives next to the
/// live database so the final rename is on the same filesystem.
fn restore_temp_path(db_path: &Path) -> PathBuf {
    let mut temp = db_path.as_os_str().to_os_string();
    temp.push(".restore.tmp");
    PathBuf::from(temp)
}

/// Move the live database's WAL/SHM sidecars aside before the atomic rename,
/// returning the moved pairs so a failed rename can put them back.
fn stage_sidecars_aside(db_path: &Path) -> std::io::Result<Vec<(PathBuf, PathBuf)>> {
    let mut moved = Vec::new();
    for suffix in ["-wal", "-shm"] {
        let live_sidecar = snapshot_sidecar(db_path, suffix);
        let aside_sidecar = snapshot_sidecar(db_path, &format!("{suffix}.restore-old"));
        let _ = std::fs::remove_file(&aside_sidecar);
        match std::fs::rename(&live_sidecar, &aside_sidecar) {
            Ok(()) => moved.push((live_sidecar, aside_sidecar)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                for (live, aside) in moved.into_iter().rev() {
                    let _ = std::fs::rename(aside, live);
                }
                return Err(e);
            }
        }
    }
    Ok(moved)
}

/// Recover sidecars moved aside by an interrupted restore. Called only while a
/// pending marker exists, so a crash after staging cannot leave the existing DB
/// without its WAL/SHM if the backup later fails validation.
fn recover_staged_sidecars(db_path: &Path) {
    for suffix in ["-wal", "-shm"] {
        let live_sidecar = snapshot_sidecar(db_path, suffix);
        let aside_sidecar = snapshot_sidecar(db_path, &format!("{suffix}.restore-old"));
        if live_sidecar.exists() || !aside_sidecar.exists() {
            continue;
        }
        if let Err(e) = std::fs::rename(&aside_sidecar, &live_sidecar) {
            tracing::error!(
                "failed to recover staged SQLite sidecar {}: {e}",
                live_sidecar.display()
            );
        }
    }
}

fn restore_staged_sidecars(staged: Vec<(PathBuf, PathBuf)>) {
    for (live, aside) in staged.into_iter().rev() {
        if let Err(e) = std::fs::rename(&aside, &live) {
            tracing::error!(
                "failed to restore pre-restore SQLite sidecar {}: {e}",
                live.display()
            );
        }
    }
}

fn remove_staged_sidecars(staged: Vec<(PathBuf, PathBuf)>) {
    for (_live, aside) in staged {
        if let Err(e) = std::fs::remove_file(&aside)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(
                "could not remove old SQLite sidecar {}: {e}",
                aside.display()
            );
        }
    }
}

/// Apply a pending restore at boot and return the restored backup's id. Any
/// failure keeps the existing DB; only the marker is removed on a bad path.
pub fn apply_pending_restore(db_path: &Path, backups_dir: &Path) -> Option<String> {
    apply_pending_restore_with(db_path, backups_dir, |backup_path, temp_path| {
        std::fs::copy(backup_path, temp_path).map(|_| ())
    })
}

/// Inner restore path with an injectable copy step so tests can interrupt the
/// copy or rename deterministically. The live database is only replaced by an
/// atomic rename of the completed, synced temporary copy.
fn apply_pending_restore_with(
    db_path: &Path,
    backups_dir: &Path,
    copy_to_temp: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Option<String> {
    let marker = backups_dir.join("restore.pending");
    let contents = std::fs::read_to_string(&marker).ok()?; // no marker — nothing to do
    recover_staged_sidecars(db_path);
    // Path then optional backup id; a path-only marker still restores, without
    // the event.
    let mut lines = contents.lines();
    let backup_path = PathBuf::from(lines.next()?.trim());
    let backup_id = lines
        .next()
        .map(|line| line.trim().to_owned())
        .filter(|s| !s.is_empty());
    // A tampered marker must never point the boot-time copy outside the backups
    // directory; canonicalizing the parent keeps a missing file reported as
    // missing rather than as an escape.
    let contained = backups_dir
        .canonicalize()
        .ok()
        .zip(backup_path.parent().and_then(|p| p.canonicalize().ok()))
        .is_some_and(|(base, parent)| parent.starts_with(&base));
    if !contained {
        tracing::error!(
            "pending restore references a path outside the backups directory; ignoring"
        );
        let _ = std::fs::remove_file(&marker);
        return None;
    }
    if !backup_path.is_file() {
        tracing::error!(
            "pending restore references a missing backup file ({}); booting with the existing database",
            backup_path.display()
        );
        let _ = std::fs::remove_file(&marker);
        return None;
    }
    if !backup_is_valid(&backup_path) {
        tracing::error!(
            "pending restore references a corrupt backup file ({}); booting with the existing database (marker kept — delete {} to cancel)",
            backup_path.display(),
            marker.display()
        );
        return None;
    }
    let temp_path = restore_temp_path(db_path);
    let staged = (|| -> std::io::Result<Vec<(PathBuf, PathBuf)>> {
        copy_to_temp(&backup_path, &temp_path)?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&temp_path)?
            .sync_all()?;
        stage_sidecars_aside(db_path)
    })();
    let staged_sidecars = match staged {
        Ok(sidecars) => sidecars,
        Err(e) => {
            let _ = std::fs::remove_file(&temp_path);
            tracing::error!(
                "restore failed ({e}); booting with the existing database (marker kept — delete {} to cancel)",
                marker.display()
            );
            return None;
        }
    };
    match std::fs::rename(&temp_path, db_path) {
        Ok(()) => {
            remove_staged_sidecars(staged_sidecars);
            let _ = std::fs::remove_file(&marker);
            tracing::warn!(
                "database restored from backup {} — restarting services against the restored DB",
                backup_path.display()
            );
            backup_id
        }
        Err(e) => {
            restore_staged_sidecars(staged_sidecars);
            let _ = std::fs::remove_file(&temp_path);
            tracing::error!(
                "restore failed ({e}); booting with the existing database (marker kept — delete {} to cancel)",
                marker.display()
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestDb, seed_user, test_db};
    use rusqlite::types::ValueRef;

    /// Tables a restore must reproduce exactly, including the FTS index and
    /// WAL-only committed rows.
    const FINGERPRINT_TABLES: &[&str] = &[
        "_sqlx_migrations",
        "activity_feed",
        "app_settings",
        "backups",
        "devices",
        "libraries",
        "media_items",
        "media_metadata",
        "playback_state",
        "scheduled_tasks",
        "search_index_rows",
        // sessions are deliberately scrubbed from backups
        "smart_playlists",
        "user_favorites",
        "users",
        // sessions, share tokens, and webhook configs are scrubbed from backups
    ];

    /// Per-table row counts plus an FNV-1a 64 hash over sorted, canonically
    /// rendered rows; independent of page layout, freelist, and WAL state, so it
    /// compares logical content.
    #[derive(Debug, PartialEq, Eq)]
    struct Fingerprint {
        tables: Vec<TableFingerprint>,
    }

    #[derive(Debug, PartialEq, Eq)]
    struct TableFingerprint {
        table: &'static str,
        rows: i64,
        /// FNV-1a 64-bit digest of the sorted, canonically rendered rows.
        hash: u64,
    }

    impl Fingerprint {
        fn of(conn: &rusqlite::Connection) -> rusqlite::Result<Self> {
            let tables = FINGERPRINT_TABLES
                .iter()
                .map(|table| table_fingerprint(conn, table))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(Self { tables })
        }

        /// Compact, diff-friendly rendering for assertion messages.
        fn summary(&self) -> String {
            self.tables
                .iter()
                .map(|t| format!("{}={} rows/fnv1a:{:016x}", t.table, t.rows, t.hash))
                .collect::<Vec<_>>()
                .join(", ")
        }
    }

    fn table_fingerprint(
        conn: &rusqlite::Connection,
        table: &'static str,
    ) -> rusqlite::Result<TableFingerprint> {
        let rows: i64 =
            conn.query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
                row.get(0)
            })?;
        let mut statement = conn.prepare(&format!("SELECT * FROM \"{table}\""))?;
        let column_count = statement.column_count();
        let mut rendered = Vec::new();
        let mut query = statement.query([])?;
        while let Some(row) = query.next()? {
            let mut line = String::new();
            for column in 0..column_count {
                if column > 0 {
                    line.push('\u{1f}'); // unit separator between columns
                }
                match row.get_ref(column)? {
                    ValueRef::Null => line.push('~'),
                    ValueRef::Integer(value) => {
                        line.push_str("i:");
                        line.push_str(&value.to_string());
                    }
                    ValueRef::Real(value) => {
                        // Hash the IEEE-754 bits so equal floats render equally.
                        line.push_str("r:");
                        line.push_str(&value.to_bits().to_string());
                    }
                    ValueRef::Text(bytes) => {
                        line.push_str("t:");
                        line.push_str(&bytes.len().to_string());
                        line.push(':');
                        line.push_str(&String::from_utf8_lossy(bytes));
                    }
                    ValueRef::Blob(bytes) => {
                        line.push_str("b:");
                        for byte in bytes {
                            line.push_str(&format!("{byte:02x}"));
                        }
                    }
                }
            }
            rendered.push(line);
        }
        // Sort before hashing: row order is not semantic, so a restore that
        // rewrites pages still fingerprints identically.
        rendered.sort_unstable();
        let mut hash = 0xcbf2_9ce4_8422_2325_u64; // FNV-1a 64-bit offset basis
        for line in &rendered {
            for byte in line.as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            // Record separator between rows, so "ab"+"c" cannot equal "a"+"bc".
            hash ^= u64::from(b'\x1e');
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Ok(TableFingerprint { table, rows, hash })
    }

    fn open_readonly(path: &Path) -> rusqlite::Connection {
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open database read-only")
    }

    fn sidecar(path: &Path, suffix: &str) -> PathBuf {
        PathBuf::from(format!("{}{suffix}", path.display()))
    }

    /// Seed one representative row per table a restore must preserve.
    async fn seed_representative_rows(db: &TestDb) -> UserId {
        let admin = seed_user(&db.handle, "admin", true).await;
        let viewer = seed_user(&db.handle, "viewer", false).await;

        let media_root = tempfile::tempdir().expect("media root");
        let library =
            crate::test_support::seed_movie_library(&db.handle, "Movies", &media_root).await;
        let movie = crate::test_support::seed_media_item(
            &db.handle,
            &library.id,
            "/media/movies/example_title.mkv",
        )
        .await;
        let second = crate::test_support::seed_media_item(
            &db.handle,
            &library.id,
            "/media/movies/arrival.mkv",
        )
        .await;
        crate::test_support::seed_media_metadata(&db.handle, &movie.id, "Example Title").await;
        crate::test_support::seed_playback_state(
            &db.handle, &db.pool, &viewer.id, &movie.id, 42.5, 8_880.0,
        )
        .await;
        crate::test_support::seed_session(&db.handle, &viewer.id).await;
        crate::test_support::seed_device(&db.handle, &viewer.id).await;
        crate::test_support::seed_user_favorite(&db.handle, &db.pool, &viewer.id, &second.id).await;
        crate::test_support::seed_smart_playlist(&db.handle, "Weekend", &viewer.id).await;
        crate::test_support::seed_scheduled_task(&db.handle, "scan", Some(&library.id.to_string()))
            .await;
        crate::test_support::seed_webhook_config(
            &db.handle,
            "https://example.test/hook",
            &["backup.created"],
            &admin.id,
        )
        .await;
        mariner_db::models::app_setting::upsert(
            &db.handle,
            "auth.session_expiry_hours",
            "24",
            crate::util::now_secs().expect("clock"),
        )
        .await
        .expect("seed app_setting");

        admin.id
    }

    fn remove_db_files(db_path: &Path) {
        for path in [
            db_path.to_path_buf(),
            sidecar(db_path, "-wal"),
            sidecar(db_path, "-shm"),
        ] {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => panic!("remove {}: {e}", path.display()),
            }
        }
    }

    async fn open_pool(path: &Path) -> SqlitePool {
        sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(false),
            )
            .await
            .expect("reopen restored DB")
    }

    #[tokio::test]
    async fn create_writes_file_and_row_in_custom_backups_dir() {
        let db = test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let backups_dir = dir.path().join("fresh-backups"); // does not exist yet
        let svc = BackupService::new(
            db.pool.clone(),
            db.db_path(),
            backups_dir.clone(),
            "Mariner".to_owned(),
        )
        .with_write_actor(db.handle.clone());
        let user = seed_user(&db.handle, "admin", true).await;

        let backup = svc.create(user.id.clone()).await.expect("create backup");
        assert!(
            Path::new(&backup.file_path).is_file(),
            "backup file on disk"
        );
        assert!(backup.size_bytes > 0);
        assert!(backups_dir.is_dir(), "backups dir auto-created");

        let list = svc.list().await.expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, backup.id);
        assert_eq!(
            list[0].created_by.as_deref(),
            Some("admin"),
            "creator stored as username"
        );

        let conn = rusqlite::Connection::open(&backup.file_path).expect("open backup");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
            .expect("users table readable");
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn backup_scrubs_secrets_and_sets_private_permissions() {
        let db = test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let backups_dir = dir.path().join("backups");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::create_dir_all(&backups_dir).expect("preexisting backups dir");
            std::fs::set_permissions(&backups_dir, std::fs::Permissions::from_mode(0o755))
                .expect("widen backups dir before test");
        }
        let svc = BackupService::new(
            db.pool.clone(),
            db.db_path(),
            backups_dir.clone(),
            "Mariner".to_owned(),
        )
        .with_write_actor(db.handle.clone());
        let admin = seed_user(&db.handle, "admin", true).await;
        let session = crate::test_support::seed_session(&db.handle, &admin.id).await;
        let share = crate::test_support::seed_share_token_server(&db.handle, &admin.id).await;
        let webhook = crate::test_support::seed_webhook_config(
            &db.handle,
            "https://hooks.example.test/services/T000/B000/super-secret-webhook-token",
            &["backup.created"],
            &admin.id,
        )
        .await;
        let secret = "super-secret-provider-key-0123456789";
        mariner_db::models::app_setting::upsert(
            &db.handle,
            "providers.tmdb.key",
            &serde_json::json!(secret).to_string(),
            crate::util::now_secs().expect("clock"),
        )
        .await
        .expect("seed secret setting");

        let backup = svc.create(admin.id.clone()).await.expect("create backup");
        let conn = rusqlite::Connection::open(&backup.file_path).expect("open backup");
        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM sessions"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM share_tokens"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM webhook_configs"), 0);
        assert_eq!(
            count("SELECT COUNT(*) FROM app_settings WHERE key = 'providers.tmdb.key'"),
            0
        );

        let raw = std::fs::read(&backup.file_path).expect("read backup bytes");
        let text = String::from_utf8_lossy(&raw);
        assert!(
            !text.contains(secret),
            "backup must not contain secret settings"
        );
        assert!(
            !text.contains(&session.token),
            "backup must not contain session tokens"
        );
        assert!(
            !text.contains(&share.token),
            "backup must not contain share tokens"
        );
        assert!(
            !text.contains(&webhook.url),
            "backup must not contain webhook credentials"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file_mode = std::fs::metadata(&backup.file_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600, "backup files must be owner-only");
            let dir_mode = std::fs::metadata(&backups_dir)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700, "backups directory must be owner-only");
        }

        svc.restore(backup.id.clone())
            .await
            .expect("restore accepted");
        let marker = backups_dir.join("restore.pending");
        assert!(marker.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&marker).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "restore marker must be owner-only");
        }
    }

    #[test]
    fn failed_snapshot_cleanup_removes_main_and_sidecar_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let snapshot = dir.path().join("snapshot.db");
        std::fs::write(&snapshot, b"main").expect("main");
        for suffix in ["-wal", "-shm", "-journal"] {
            std::fs::write(snapshot_sidecar(&snapshot, suffix), suffix).expect("sidecar");
        }
        remove_snapshot_files(&snapshot);
        assert!(!snapshot.exists());
        for suffix in ["-wal", "-shm", "-journal"] {
            assert!(!snapshot_sidecar(&snapshot, suffix).exists());
        }
    }

    #[tokio::test]
    async fn tampered_backup_path_outside_backups_dir_is_refused() {
        use mariner_db::write_actor::{SqlValue, TableName, WritePriority};

        let db = test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let backups_dir = dir.path().join("backups");
        let svc = BackupService::new(
            db.pool.clone(),
            db.db_path(),
            backups_dir.clone(),
            "Mariner".to_owned(),
        )
        .with_write_actor(db.handle.clone());
        let user = seed_user(&db.handle, "admin", true).await;
        let backup = svc.create(user.id.clone()).await.expect("create backup");

        db.handle
            .update(
                WritePriority::Low,
                TableName::Backups,
                vec!["file_path"],
                vec![SqlValue::text("/etc/passwd")],
                vec!["id"],
                vec![SqlValue::text(backup.id.to_string())],
            )
            .await
            .expect("tamper");

        assert!(svc.file_path(backup.id.clone()).await.is_err());
        assert!(svc.delete(backup.id).await.is_err());
    }

    #[tokio::test]
    async fn delete_removes_row_and_file() {
        let db = test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let svc = BackupService::new(
            db.pool.clone(),
            db.db_path(),
            dir.path().join("backups"),
            "Mariner".to_owned(),
        )
        .with_write_actor(db.handle.clone());
        let user = seed_user(&db.handle, "admin", true).await;
        let backup = svc.create(user.id).await.expect("create");
        let file = PathBuf::from(&backup.file_path);
        assert!(file.exists());

        svc.delete(backup.id.clone()).await.expect("delete");
        assert!(!file.exists(), "file removed");
        assert!(svc.list().await.expect("list").is_empty());
        // Deleting a missing row is an error; the route maps it to 404.
        let err = svc.delete(backup.id).await.expect_err("second delete");
        assert!(matches!(err, BackupError::Repository(_)));
    }

    #[tokio::test]
    async fn restore_marker_applies_at_boot_and_rolls_back_mutations() {
        let db = test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let backups_dir = dir.path().join("backups");
        let svc = BackupService::new(
            db.pool.clone(),
            db.db_path(),
            backups_dir.clone(),
            "Mariner".to_owned(),
        )
        .with_write_actor(db.handle.clone());
        let user = seed_user(&db.handle, "admin", true).await;
        let backup = svc.create(user.id).await.expect("create");

        seed_user(&db.handle, "latecomer", false).await;

        let accepted = svc
            .restore(backup.id.clone())
            .await
            .expect("restore accepted");
        assert!(accepted.restart_required);
        assert!(backups_dir.join("restore.pending").is_file());

        // Apply the hook against a fresh target path, as a real restart would; a
        // stale -wal is planted first and must be removed.
        let target = dir.path().join("restored.db");
        std::fs::write(format!("{}-wal", target.display()), b"stale").expect("stale wal");
        std::fs::write(format!("{}-shm", target.display()), b"stale").expect("stale shm");
        let expected_id = backup.id.to_string();
        assert_eq!(
            apply_pending_restore(&target, &backups_dir).as_deref(),
            Some(expected_id.as_str()),
            "restore applied and returns the backup id"
        );
        assert!(
            !backups_dir.join("restore.pending").exists(),
            "marker consumed"
        );
        assert!(
            !Path::new(&format!("{}-wal", target.display())).exists(),
            "stale WAL removed"
        );
        assert!(
            !Path::new(&format!("{}-shm", target.display())).exists(),
            "stale SHM removed"
        );

        let pool = open_pool(&target).await;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&pool)
            .await
            .expect("count");
        assert_eq!(count, 1, "rollback to backup point");
        pool.close().await;
    }

    #[tokio::test]
    async fn apply_pending_restore_keeps_existing_db_when_backup_missing() {
        let db = test_db().await;
        seed_user(&db.handle, "admin", true).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let backups_dir = dir.path().join("backups");
        let db_path = db.db_path();
        std::fs::create_dir_all(&backups_dir).expect("dir");
        let marker = backups_dir.join("restore.pending");
        std::fs::write(&marker, "/nonexistent/backup.db").expect("marker");

        assert!(apply_pending_restore(&db_path, &backups_dir).is_none());
        assert!(!marker.exists(), "bad marker removed");
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&db.pool)
            .await
            .expect("count");
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn restore_rejects_corrupt_backup_and_boot_keeps_existing_db() {
        let db = test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let backups_dir = dir.path().join("backups");
        let svc = BackupService::new(
            db.pool.clone(),
            db.db_path(),
            backups_dir.clone(),
            "Mariner".to_owned(),
        )
        .with_write_actor(db.handle.clone());
        let user = seed_user(&db.handle, "admin", true).await;
        let backup = svc.create(user.id).await.expect("create");
        std::fs::write(&backup.file_path, b"this is not a sqlite database").expect("corrupt");

        let err = svc
            .restore(backup.id.clone())
            .await
            .expect_err("corrupt backup rejected");
        assert!(matches!(err, BackupError::RestoreFailed(_)));
        assert!(
            !backups_dir.join("restore.pending").exists(),
            "no marker for a rejected restore"
        );

        // A hand-placed marker leaves the DB intact and is kept for investigation.
        std::fs::write(backups_dir.join("restore.pending"), &backup.file_path).expect("marker");
        assert!(apply_pending_restore(&db.db_path(), &backups_dir).is_none());
        assert!(
            backups_dir.join("restore.pending").exists(),
            "marker kept so the admin can cancel or fix the backup"
        );
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&db.pool)
            .await
            .expect("count");
        assert_eq!(count, 1, "existing DB untouched");
    }

    /// An interrupted/failed copy never touches the live database: the old DB
    /// remains intact and the marker stays retryable on the next boot.
    #[tokio::test]
    async fn failed_restore_copy_keeps_live_db_intact_and_marker_retryable() {
        let mut db = test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let backups_dir = dir.path().join("backups");
        let live_path = db.db_path();
        let svc = BackupService::new(
            db.pool.clone(),
            live_path.clone(),
            backups_dir.clone(),
            "Mariner".to_owned(),
        )
        .with_write_actor(db.handle.clone());
        let admin = seed_user(&db.handle, "admin", true).await;
        let backup = svc.create(admin.id).await.expect("create");
        seed_user(&db.handle, "latecomer", false).await;
        let expected_id = backup.id.to_string();
        svc.restore(backup.id).await.expect("restore accepted");
        db.shutdown().await;

        let temp = restore_temp_path(&live_path);
        let failed = apply_pending_restore_with(&live_path, &backups_dir, |_src, dst| {
            std::fs::write(dst, b"partial restore copy").expect("write partial");
            Err(std::io::Error::other("injected copy failure"))
        });
        assert!(failed.is_none(), "failed restore reports no applied id");
        assert!(
            !temp.exists(),
            "a failed restore removes its partial temp file"
        );
        assert!(
            backups_dir.join("restore.pending").is_file(),
            "the marker stays so the next boot can retry"
        );

        let pool = open_pool(&live_path).await;
        mariner_db::maintenance::quick_check(&pool)
            .await
            .expect("original DB still passes quick_check");
        let late_users: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = 'latecomer'")
                .fetch_one(&pool)
                .await
                .expect("count late users");
        assert_eq!(late_users, 1, "failed restore leaves the live DB untouched");
        pool.close().await;

        assert_eq!(
            apply_pending_restore(&live_path, &backups_dir).as_deref(),
            Some(expected_id.as_str()),
            "retry after the failure succeeds"
        );
        assert!(
            !backups_dir.join("restore.pending").exists(),
            "successful retry consumes the marker"
        );
        assert!(!temp.exists(), "successful restore leaves no temp file");

        let pool = open_pool(&live_path).await;
        mariner_db::maintenance::quick_check(&pool)
            .await
            .expect("restored DB passes quick_check");
        let late_users: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = 'latecomer'")
                .fetch_one(&pool)
                .await
                .expect("count late users");
        assert_eq!(late_users, 0, "retry restored the backup point");
        pool.close().await;
    }

    /// A failure at the final atomic rename keeps the old DB intact and the
    /// marker preserved for retry.
    #[tokio::test]
    async fn failed_restore_rename_keeps_live_db_and_marker() {
        let mut db = test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let backups_dir = dir.path().join("backups");
        let live_path = db.db_path();
        let svc = BackupService::new(
            db.pool.clone(),
            live_path.clone(),
            backups_dir.clone(),
            "Mariner".to_owned(),
        )
        .with_write_actor(db.handle.clone());
        let admin = seed_user(&db.handle, "admin", true).await;
        let backup = svc.create(admin.id).await.expect("create");
        seed_user(&db.handle, "latecomer", false).await;
        svc.restore(backup.id).await.expect("restore accepted");
        db.shutdown().await;

        // The copy step stages a directory at the temp path. File::open and
        // sync_all succeed on it, then std::fs::rename(temp, live) really
        // fails with ENOTDIR before the live DB is replaced.
        let failed = apply_pending_restore_with(&live_path, &backups_dir, |_src, dst| {
            std::fs::create_dir(dst)?;
            Ok(())
        });
        assert!(failed.is_none());
        assert!(
            backups_dir.join("restore.pending").is_file(),
            "marker kept for retry"
        );

        let pool = open_pool(&live_path).await;
        let late_users: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = 'latecomer'")
                .fetch_one(&pool)
                .await
                .expect("count late users");
        assert_eq!(
            late_users, 1,
            "failed rename leaves the original live DB intact"
        );
        pool.close().await;
    }

    #[test]
    fn crash_left_staged_sidecars_are_recovered_before_invalid_backup_boot() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("live.db");
        let backups_dir = dir.path().join("backups");
        std::fs::create_dir_all(&backups_dir).expect("backups dir");
        std::fs::write(&db_path, b"old-db").expect("old db");
        let wal = snapshot_sidecar(&db_path, "-wal");
        let shm = snapshot_sidecar(&db_path, "-shm");
        let aside_wal = snapshot_sidecar(&db_path, "-wal.restore-old");
        let aside_shm = snapshot_sidecar(&db_path, "-shm.restore-old");
        std::fs::write(&aside_wal, b"old-wal").expect("aside wal");
        std::fs::write(&aside_shm, b"old-shm").expect("aside shm");
        let missing_backup = backups_dir.join("missing.db");
        std::fs::write(
            backups_dir.join("restore.pending"),
            format!("{}\n", missing_backup.display()),
        )
        .expect("marker");

        assert!(apply_pending_restore(&db_path, &backups_dir).is_none());
        assert_eq!(std::fs::read(&wal).expect("recovered wal"), b"old-wal");
        assert_eq!(std::fs::read(&shm).expect("recovered shm"), b"old-shm");
        assert!(!aside_wal.exists(), "recovered aside WAL is moved");
        assert!(!aside_shm.exists(), "recovered aside SHM is moved");
    }

    #[test]
    fn staging_sidecars_aside_round_trips_on_failure() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("live.db");
        let wal = snapshot_sidecar(&db_path, "-wal");
        let shm = snapshot_sidecar(&db_path, "-shm");
        std::fs::write(&wal, b"old-wal").expect("plant wal");
        std::fs::write(&shm, b"old-shm").expect("plant shm");

        let staged = stage_sidecars_aside(&db_path).expect("stage sidecars");
        assert!(!wal.exists(), "WAL moved aside");
        assert!(!shm.exists(), "SHM moved aside");
        assert_eq!(staged.len(), 2);
        restore_staged_sidecars(staged);
        assert_eq!(std::fs::read(&wal).expect("wal restored"), b"old-wal");
        assert_eq!(std::fs::read(&shm).expect("shm restored"), b"old-shm");
        assert!(
            !snapshot_sidecar(&db_path, "-wal.restore-old").exists(),
            "aside WAL name is gone after restore"
        );
    }

    /// Seed a DB, back it up, wipe it and its sidecars, restore, then assert
    /// identical per-table counts and row hashes.
    #[tokio::test]
    async fn backup_wipe_restore_round_trips_logical_fingerprint() {
        let mut db = test_db().await;
        let admin_id = seed_representative_rows(&db).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let backups_dir = dir.path().join("backups");
        let live_path = db.db_path();
        let svc = BackupService::new(
            db.pool.clone(),
            live_path.clone(),
            backups_dir.clone(),
            "Mariner".to_owned(),
        )
        .with_write_actor(db.handle.clone());

        // Captured before the backup row is inserted — the snapshot excludes it.
        let expected = Fingerprint::of(&open_readonly(&live_path)).expect("fingerprint live DB");
        println!(
            "[R6] backup drill fingerprint ({} tables): {}",
            expected.tables.len(),
            expected.summary()
        );

        // A populated -wal sidecar is the state a plain file copy would miss.
        let wal = sidecar(&live_path, "-wal");
        assert!(wal.is_file(), "live DB has a WAL sidecar before backup");
        assert!(
            std::fs::metadata(&wal).expect("wal metadata").len() > 0,
            "WAL sidecar has committed frames before backup"
        );

        let backup = svc.create(admin_id).await.expect("create backup");
        // Not a file copy: the snapshot includes rows that lived only in the WAL.
        let snapshot = Fingerprint::of(&open_readonly(Path::new(&backup.file_path)))
            .expect("fingerprint backup file");
        assert_eq!(
            snapshot,
            expected,
            "online backup captured the same logical content\nlive:     {}\nbackup:   {}",
            expected.summary(),
            snapshot.summary()
        );

        let latecomer = seed_user(&db.handle, "latecomer", false).await;
        crate::test_support::seed_session(&db.handle, &latecomer.id).await;
        mariner_db::models::app_setting::upsert(
            &db.handle,
            "auth.session_expiry_hours",
            "1",
            crate::util::now_secs().expect("clock"),
        )
        .await
        .expect("late setting");
        assert_ne!(
            Fingerprint::of(&open_readonly(&live_path)).expect("fingerprint mutated DB"),
            expected,
            "post-backup mutations change the live fingerprint"
        );

        let accepted = svc
            .restore(backup.id.clone())
            .await
            .expect("restore accepted");
        assert!(accepted.restart_required);
        let marker = backups_dir.join("restore.pending");
        assert!(marker.is_file(), "restore marker written");

        // Simulate the operator wiping the DB then booting with the marker:
        // shutting the pool and actor down is what a real exit does, and the
        // stale sidecars model a crashed WAL the restore must not inherit.
        db.shutdown().await;
        remove_db_files(&live_path);
        assert!(!live_path.exists(), "live DB wiped");
        std::fs::write(sidecar(&live_path, "-wal"), b"stale-wal").expect("plant stale wal");
        std::fs::write(sidecar(&live_path, "-shm"), b"stale-shm").expect("plant stale shm");

        let expected_id = backup.id.to_string();
        assert_eq!(
            apply_pending_restore(&live_path, &backups_dir).as_deref(),
            Some(expected_id.as_str()),
            "restore applied from the pending marker"
        );
        assert!(!marker.exists(), "restore marker consumed");
        assert!(
            !sidecar(&live_path, "-wal").exists(),
            "restore removes stale WAL state"
        );
        assert!(
            !sidecar(&live_path, "-shm").exists(),
            "restore removes stale SHM state"
        );

        let pool = open_pool(&live_path).await;
        mariner_db::maintenance::quick_check(&pool)
            .await
            .expect("restored DB passes PRAGMA quick_check");
        println!("[R6] restored DB quick_check: ok");
        let restored =
            Fingerprint::of(&open_readonly(&live_path)).expect("fingerprint restored DB");
        assert_eq!(
            restored,
            expected,
            "restore reproduced the backup's logical content exactly\nrestored: {}\nexpected: {}",
            restored.summary(),
            expected.summary()
        );

        let late_users: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = 'latecomer'")
                .fetch_one(&pool)
                .await
                .expect("count late users");
        assert_eq!(late_users, 0, "post-backup user rolled back");
        let backup_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM backups")
            .fetch_one(&pool)
            .await
            .expect("count backups");
        assert_eq!(
            backup_rows, 0,
            "the backups control plane reverts to the snapshot point too"
        );
        pool.close().await;
    }

    /// A backup must include rows that live only in the WAL, and the restore must
    /// leave no stale WAL behind.
    #[tokio::test]
    async fn backup_created_with_live_wal_restores_committed_rows_and_drops_stale_wal() {
        let mut db = test_db().await;
        let admin_id = seed_representative_rows(&db).await;
        let live_path = db.db_path();

        // WAL auto-checkpoint fires at 1000 pages, so these frames stay in the
        // -wal while the backup runs.
        let now = crate::util::now_secs().expect("clock");
        for index in 0..200 {
            crate::test_support::seed_activity_feed_entry(
                &db.pool,
                "drill.bulk",
                &format!("{{\"index\":{index}}}"),
                now + index,
            )
            .await;
        }
        let wal = sidecar(&live_path, "-wal");
        assert!(
            std::fs::metadata(&wal).map(|meta| meta.len()).unwrap_or(0) > 0,
            "WAL holds uncheckpointed frames before the backup"
        );

        let dir = tempfile::tempdir().expect("tempdir");
        let backups_dir = dir.path().join("backups");
        let svc = BackupService::new(
            db.pool.clone(),
            live_path.clone(),
            backups_dir.clone(),
            "Mariner".to_owned(),
        )
        .with_write_actor(db.handle.clone());

        let expected = Fingerprint::of(&open_readonly(&live_path)).expect("fingerprint live DB");
        assert_eq!(
            expected
                .tables
                .iter()
                .find(|table| table.table == "activity_feed")
                .expect("activity_feed fingerprinted")
                .rows,
            200,
            "all 200 WAL-resident rows are visible to the live fingerprint"
        );

        let backup = svc.create(admin_id).await.expect("create backup");
        let snapshot = Fingerprint::of(&open_readonly(Path::new(&backup.file_path)))
            .expect("fingerprint backup file");
        assert_eq!(
            snapshot,
            expected,
            "backup includes rows that were only in the WAL\nlive:   {}\nbackup: {}",
            expected.summary(),
            snapshot.summary()
        );
        let wal_backup_count: i64 = open_readonly(Path::new(&backup.file_path))
            .query_row(
                "SELECT COUNT(*) FROM activity_feed WHERE event_name = 'drill.bulk'",
                [],
                |row| row.get(0),
            )
            .expect("count WAL rows in backup");
        assert_eq!(
            wal_backup_count, 200,
            "the online backup copied WAL-resident rows"
        );

        let accepted = svc
            .restore(backup.id.clone())
            .await
            .expect("restore accepted");
        assert!(accepted.restart_required);

        db.shutdown().await;
        remove_db_files(&live_path);
        std::fs::write(sidecar(&live_path, "-wal"), b"stale-wal").expect("plant stale wal");
        std::fs::write(sidecar(&live_path, "-shm"), b"stale-shm").expect("plant stale shm");

        let expected_id = backup.id.to_string();
        assert_eq!(
            apply_pending_restore(&live_path, &backups_dir).as_deref(),
            Some(expected_id.as_str()),
            "restore applied"
        );
        assert!(
            !sidecar(&live_path, "-wal").exists(),
            "no stale WAL after restore"
        );
        assert!(
            !sidecar(&live_path, "-shm").exists(),
            "no stale SHM after restore"
        );

        let pool = open_pool(&live_path).await;
        mariner_db::maintenance::quick_check(&pool)
            .await
            .expect("restored DB passes PRAGMA quick_check");
        let restored_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM activity_feed WHERE event_name = 'drill.bulk'",
        )
        .fetch_one(&pool)
        .await
        .expect("count restored WAL rows");
        assert_eq!(
            restored_count, 200,
            "WAL-resident rows survived the wipe/restore"
        );
        pool.close().await;
    }
}
