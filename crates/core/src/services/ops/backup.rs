//! Backup service — database snapshot, list, delete, download, restore.
//!
//! Snapshots use the rusqlite online-backup API: the only supported way to
//! copy a live SQLite database while the WriteActor may hold a write lock.
//! Restore is a **full-DB rollback** applied at next boot via a marker file —
//! users, settings overrides, scan schedules, and the backups list itself all
//! revert to the backup point.

use crate::services::ServiceError;
use crate::{BackupId, UserId};
use mariner_db::models::backup::{self, Backup};
use mariner_db::models::error::ModelError;
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Errors from the backup service.
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum BackupError {
    /// A repository error surfaced by the underlying query.
    #[error(transparent)]
    Repository(#[from] ModelError),

    /// The backup file is missing on disk or the backup itself failed.
    #[error("backup operation failed: {0}")]
    RestoreFailed(String),

    /// The single-writer handle was not attached.
    #[error("write actor is not configured")]
    WriteActorNotConfigured,

    /// The stored backup path escapes the configured backups directory.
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

/// Result of a restore request — the UI shows the restart banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreAccepted {
    pub restart_required: bool,
}

/// Database backups: create/list/delete/download + marker-based restore.
#[derive(Clone)]
pub struct BackupService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    db_path: PathBuf,
    backups_dir: PathBuf,
    /// Server display name — baked into the backup file name so a directory
    /// of backups is readable at a glance (`SERVER_DATE_TIME_mariner_backup.db`).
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

    /// Attach the write actor. Called from the binary crate.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Attach the event bus so `backup.created` reaches subscribers.
    pub fn with_events(mut self, events: crate::events::EventBus) -> Self {
        self.events = Some(events);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, BackupError> {
        self.write_actor
            .as_ref()
            .ok_or(BackupError::WriteActorNotConfigured)
    }

    /// The backups directory (created on first use).
    pub fn backups_dir(&self) -> &Path {
        &self.backups_dir
    }

    /// Create a backup: snapshot the live DB into `{backups_dir}/...` and
    /// record the row. Blocking fs work runs in `spawn_blocking`.
    pub async fn create(&self, admin_id: UserId) -> Result<Backup, BackupError> {
        let id = BackupId::new();
        let now = crate::util::now_secs()?;
        // Human-readable file name — `SERVER_NAME_DATE_TIME_mariner_backup.db`
        // (ADR: readable backup dirs beat opaque UUID names). A same-second
        // create is disambiguated with a numeric suffix so two rapid backups
        // never overwrite each other.
        let stamp = crate::util::format_utc_timestamp(now);
        let server = sanitize_file_part(&self.server_name);
        let base_name = format!("{server}_{stamp}_mariner_backup.db");
        let db_path = self.db_path.clone();
        let backups_dir = self.backups_dir.clone();
        let dest_for_task = backups_dir.join(&base_name);

        // The creator's username (displayed in the Backups table) — resolved
        // before the fs work so a deleted admin surfaces as a plain error.
        let creator = mariner_db::models::user::find_by_id(&self.pool, admin_id.clone())
            .await
            .map(|u| u.username)?;

        // The canonical absolute path is what gets persisted — a relative
        // `backups_dir` (the `./data/backups` default) would otherwise break
        // delete/restore/download if the process CWD ever changes. All the
        // blocking fs work is one `spawn_blocking` pass.
        let (size_bytes, file_path) =
            tokio::task::spawn_blocking(move || -> Result<(i64, String), BackupError> {
                std::fs::create_dir_all(&backups_dir)?;
                // Same-second uniqueness: bump a numeric suffix until the name
                // is free (the common case takes the first iteration).
                let mut dest = dest_for_task;
                let mut attempt = 1u32;
                while dest.exists() {
                    dest = backups_dir.join(format!("{base_name}_{}", attempt + 1));
                    attempt += 1;
                }
                backup_db_to(&db_path, &dest)?;
                let size = std::fs::metadata(&dest)
                    .map(|m| m.len() as i64)
                    .map_err(BackupError::from)?;
                let canonical = std::fs::canonicalize(&dest).map_err(BackupError::from)?;
                Ok((size, canonical.to_string_lossy().to_string()))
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

    /// A single backup by id.
    pub async fn get(&self, id: BackupId) -> Result<Backup, BackupError> {
        Ok(backup::find_by_id(&self.pool, id).await?)
    }

    /// Resolve a stored backup file path, refusing anything outside
    /// `backups_dir` (defense in depth against a tampered row).
    ///
    /// When the file exists it is canonicalized in full, so a symlink inside
    /// `backups_dir` that points outside is resolved and rejected. When the
    /// file is gone (removed out of band — `delete` must stay idempotent) the
    /// *parent* directory is canonicalized and the file name joined, which
    /// keeps the check meaningful without requiring the file. Async `tokio::fs`
    /// keeps the blocking syscalls off the executor.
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

    /// Delete a backup row and its file. Idempotent.
    pub async fn delete(&self, id: BackupId) -> Result<(), BackupError> {
        let backup = backup::find_by_id(&self.pool, id.clone()).await?;
        let path = self.contained_path(&backup.file_path).await?;
        // Blocking fs work in one spawn_blocking pass.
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

    /// Absolute path to a backup file (download attachment target).
    pub async fn file_path(&self, id: BackupId) -> Result<PathBuf, BackupError> {
        let backup = backup::find_by_id(&self.pool, id).await?;
        self.contained_path(&backup.file_path).await
    }

    /// Request a restore: verify the file exists and is a valid SQLite
    /// database, drop a marker, and require a restart. The boot hook applies
    /// the copy.
    pub async fn restore(&self, id: BackupId) -> Result<RestoreAccepted, BackupError> {
        let backup = backup::find_by_id(&self.pool, id.clone()).await?;
        let path = self.contained_path(&backup.file_path).await?;
        let marker = self.backups_dir.join("restore.pending");
        // Blocking fs work + DB validation in one spawn_blocking pass.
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
            // Delete any stale marker from a previous cancelled restore.
            let _ = std::fs::remove_file(&marker);
            // Two lines: the backup path, then the backup id (kept out of the
            // new human-readable filename, but needed for `backup.restored`).
            std::fs::write(&marker, format!("{}\n{}\n", path.display(), backup.id))?;
            Ok(())
        })
        .await
        .map_err(|e| BackupError::RestoreFailed(format!("restore task failed: {e}")))??;
        Ok(RestoreAccepted {
            restart_required: true,
        })
    }
}

/// Keep only filesystem-safe characters in a backup file-name part — server
/// names are free text, and a `/` or space would break the file name or the
/// download attachment header.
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

/// Snapshot the source DB into `dest` via the rusqlite online-backup API.
///
/// The source connection is opened read-only with a busy timeout so it never
/// blocks the WriteActor beyond the timeout window.
fn backup_db_to(db_path: &Path, dest: &Path) -> Result<(), BackupError> {
    use rusqlite::OpenFlags;
    let src = rusqlite::Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    src.busy_timeout(std::time::Duration::from_secs(5))?;
    let mut dst = rusqlite::Connection::open(dest)?;
    let backup = rusqlite::backup::Backup::new(&src, &mut dst)?;
    backup.run_to_completion(5, std::time::Duration::from_millis(100), None)?;
    Ok(())
}

/// True when `path` opens as a read-only SQLite database, passes a
/// `PRAGMA quick_check` integrity scan, **and** carries Mariner's schema
/// marker tables. A restore must never swap in a truncated, corrupt, or
/// foreign SQLite file — that would leave the server unbootable.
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
    // Mariner schema marker: the users table + the sqlx migration ledger
    // must exist, or this is a valid-but-foreign database.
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

/// Apply a pending restore at boot: verify the backup file, copy it over the
/// DB path, drop stale WAL/SHM files, remove the marker. Returns the restored
/// backup's id (`Some`) when a restore was applied; `None` when there was no
/// marker, the marker referenced a missing/corrupt backup, or the copy failed
/// — the existing DB is always kept (never brick the server) and failures log
/// loudly.
pub fn apply_pending_restore(db_path: &Path, backups_dir: &Path) -> Option<String> {
    let marker = backups_dir.join("restore.pending");
    let contents = std::fs::read_to_string(&marker).ok()?; // no marker — nothing to do
                                                           // Two lines: backup path, then backup id. The id line is optional (older
                                                           // markers) — a bare path-only marker still restores, just without the event.
    let mut lines = contents.lines();
    let backup_path = PathBuf::from(lines.next()?.trim());
    let backup_id = lines
        .next()
        .map(|line| line.trim().to_owned())
        .filter(|s| !s.is_empty());
    // A tampered marker must never point the boot-time copy outside the
    // backups directory (defense in depth, same rule as `contained_path`).
    // Canonicalize the parent so a missing file reports "missing" below, not a
    // spurious "outside backups_dir".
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
    match std::fs::copy(&backup_path, db_path) {
        Ok(_) => {
            let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
            let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
            let _ = std::fs::remove_file(&marker);
            tracing::warn!(
                "database restored from backup {} — restarting services against the restored DB",
                backup_path.display()
            );
            backup_id
        }
        Err(e) => {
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
    use crate::test_support::{seed_user, test_db, TestDb};
    use rusqlite::types::ValueRef;

    /// Tables whose rows a 0.1.0 restore must reproduce exactly: accounts,
    /// library content, playback/session state, the operator control plane,
    /// and the SQLx migration ledger (schema version). `search_index_rows`
    /// proves the FTS mapping survived; `activity_feed` proves rows committed
    /// while only in the WAL are part of the snapshot.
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
        "sessions",
        "smart_playlists",
        "user_favorites",
        "users",
        "webhook_configs",
    ];

    /// A content-level fingerprint of the database: per-table row counts plus
    /// an FNV-1a 64 hash over each table's rows rendered canonically and
    /// sorted. It is independent of page layout, freelist state, and WAL
    /// contents, so it compares two databases by logical content rather than
    /// by bytes — exactly what a restore must preserve.
    #[derive(Debug, PartialEq, Eq)]
    struct Fingerprint {
        tables: Vec<TableFingerprint>,
    }

    #[derive(Debug, PartialEq, Eq)]
    struct TableFingerprint {
        table: &'static str,
        rows: i64,
        /// FNV-1a 64-bit digest of the table's sorted, canonically rendered rows.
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
        // Row order is not semantic: sort before hashing so a restore that
        // rewrites pages or the freelist still fingerprints identically.
        rendered.sort_unstable();
        let mut hash = 0xcbf2_9ce4_8422_2325_u64; // FNV-1a 64-bit offset basis
        for line in &rendered {
            for byte in line.as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            // Record separator between rows: hash the set of rows, not an
            // ambiguous concatenation where "ab"+"c" could equal "a"+"bc".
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

    /// Seed one representative row (or small set) per table a restore must
    /// preserve. Returns the admin id for the backup service call.
    async fn seed_representative_rows(db: &TestDb) -> UserId {
        let admin = seed_user(&db.handle, "admin", true).await;
        let viewer = seed_user(&db.handle, "viewer", false).await;

        let media_root = tempfile::tempdir().expect("media root");
        let library =
            crate::test_support::seed_movie_library(&db.handle, "Movies", &media_root).await;
        let movie = crate::test_support::seed_media_item(
            &db.handle,
            &library.id,
            "/media/movies/inception.mkv",
        )
        .await;
        let second = crate::test_support::seed_media_item(
            &db.handle,
            &library.id,
            "/media/movies/arrival.mkv",
        )
        .await;
        crate::test_support::seed_media_metadata(&db.handle, &movie.id, "Inception").await;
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

    /// Delete the live database and both sidecars, ignoring absent files.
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

        // The backup is a real SQLite DB.
        let conn = rusqlite::Connection::open(&backup.file_path).expect("open backup");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
            .expect("users table readable");
        assert_eq!(count, 1);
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

        // Tamper the row to point outside backups_dir.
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
        // Deleting the missing row is an error (the route maps it to 404).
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

        // Mutate: add a second user after the backup.
        seed_user(&db.handle, "latecomer", false).await;

        // Request restore → marker written.
        let accepted = svc
            .restore(backup.id.clone())
            .await
            .expect("restore accepted");
        assert!(accepted.restart_required);
        assert!(backups_dir.join("restore.pending").is_file());

        // Boot: apply the hook against a FRESH target path (the live DB has
        // an active WriteActor connection — restore targets the path the
        // server would open after a real restart). A stale -wal is planted
        // first and must be removed.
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
        // DB untouched + still reads the seeded user.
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
        // Corrupt the backup file after creation.
        std::fs::write(&backup.file_path, b"this is not a sqlite database").expect("corrupt");

        // The restore request is rejected up front — no marker written.
        let err = svc
            .restore(backup.id.clone())
            .await
            .expect_err("corrupt backup rejected");
        assert!(matches!(err, BackupError::RestoreFailed(_)));
        assert!(
            !backups_dir.join("restore.pending").exists(),
            "no marker for a rejected restore"
        );

        // A marker hand-placed against the corrupt file leaves the existing
        // DB intact at boot, and the marker is kept for investigation.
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

    /// R6 backup drill: seed a real SQLite DB → online backup → wipe the live
    /// DB (and its sidecars) → restore through the pending-restore path →
    /// assert the logical content is byte-for-byte equivalent in meaning
    /// (same per-table counts and row hashes) and quick_check passes.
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

        // The state the backup must preserve — captured before the backup row
        // itself is inserted (the snapshot intentionally excludes it).
        let expected = Fingerprint::of(&open_readonly(&live_path)).expect("fingerprint live DB");
        println!(
            "[R6] backup drill fingerprint ({} tables): {}",
            expected.tables.len(),
            expected.summary()
        );

        // The live DB is in WAL mode with a populated -wal sidecar: the drill
        // covers the state a file copy would get wrong.
        let wal = sidecar(&live_path, "-wal");
        assert!(wal.is_file(), "live DB has a WAL sidecar before backup");
        assert!(
            std::fs::metadata(&wal).expect("wal metadata").len() > 0,
            "WAL sidecar has committed frames before backup"
        );

        let backup = svc.create(admin_id).await.expect("create backup");
        // Online backup, not a file copy: the snapshot is a complete logical
        // copy of the live DB, including rows that lived only in the WAL.
        let snapshot = Fingerprint::of(&open_readonly(Path::new(&backup.file_path)))
            .expect("fingerprint backup file");
        assert_eq!(
            snapshot,
            expected,
            "online backup captured the same logical content\nlive:     {}\nbackup:   {}",
            expected.summary(),
            snapshot.summary()
        );

        // Mutate after the snapshot: every one of these must disappear on restore.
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

        // Simulate the operator wiping the live DB before the restart, then
        // booting with the marker in place. Shutting the pool + actor down is
        // what a real process exit does; the stale sidecars model a crashed
        // WAL lifetime that the restore must not inherit.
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

        // Reopen exactly like the server's next boot: pool, quick_check, then
        // compare the logical fingerprint.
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

        // Rollback, not merge: the post-snapshot rows are gone.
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

    /// A backup created while committed rows live only in the WAL must include
    /// those rows, and the restore must leave no stale WAL behind.
    #[tokio::test]
    async fn backup_created_with_live_wal_restores_committed_rows_and_drops_stale_wal() {
        let mut db = test_db().await;
        let admin_id = seed_representative_rows(&db).await;
        let live_path = db.db_path();

        // Commit a batch through the pool; WAL auto-checkpoint fires at 1000
        // pages, so these frames stay in the -wal while the backup runs.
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
