//! Only `restore.pending` grants permission to replace the database. A claimed
//! request can be discarded at any time, including after a crash mid-copy.
use super::{BackupId, backup_is_valid, snapshot_sidecar};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const CLAIM: &str = "restore.consumed.";

#[derive(serde::Serialize, serde::Deserialize)]
enum Authorization {
    Once { path: PathBuf, id: BackupId },
}

fn sync_parent(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::File::open(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?
    .sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

pub(super) fn authorize(marker: &Path, path: &Path, id: &BackupId) -> io::Result<()> {
    let temp = marker.with_file_name(format!("restore.request.{}", Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let result = (|| {
        let request = Authorization::Once {
            path: path.to_owned(),
            id: id.clone(),
        };
        file.write_all(&serde_json::to_vec(&request)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, marker)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result?;
    // The atomic rename is the scheduling commit point. Never tell the admin
    // a request was rejected while that very request is now active.
    if let Err(e) = sync_parent(marker) {
        tracing::warn!("restore authorized, directory sync failed: {e}");
    }
    Ok(())
}

fn staging_path(db: &Path, token: Uuid) -> PathBuf {
    snapshot_sidecar(db, &format!(".restore.{token}.tmp"))
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub(super) fn cleanup_claim(db: &Path, claim: &Path, token: Uuid) -> io::Result<()> {
    let stage = staging_path(db, token);
    for suffix in ["-wal", "-shm", "-journal", ""] {
        remove_if_present(&snapshot_sidecar(&stage, suffix))?;
    }
    // Keep the receipt until every temporary file is gone so a later run can retry.
    remove_if_present(claim)
}

/// Runs only after boot, when no restore can be in flight. Never follow a
/// path supplied by a marker or sweep live SQLite files or legacy evidence.
pub(crate) fn cleanup_restores(db: &Path, dir: &Path) -> io::Result<usize> {
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        other => other?,
    };
    let mut removed = 0;
    let mut failure = None;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(suffix) = name.to_str().and_then(|s| s.strip_prefix(CLAIM)) else {
            continue;
        };
        let Ok(token) = Uuid::parse_str(suffix) else {
            continue;
        };
        if token.to_string() != suffix || !entry.file_type()?.is_file() {
            continue;
        }
        match cleanup_claim(db, &entry.path(), token) {
            Ok(()) => removed += 1,
            Err(e) => failure = Some(e),
        }
    }
    failure.map_or(Ok(removed), Err)
}

/// Let SQLite recover/checkpoint its own committed pages before the swap.
/// A crash can then leave only an intact old database or an intact new one;
/// there is no interval with the old DB detached from its WAL.
fn prepare_live_database(db: &Path, token: Uuid) -> io::Result<()> {
    let exists = db.try_exists()?;
    if exists {
        let conn =
            rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
                .map_err(io::Error::other)?;
        let busy: i64 = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
            .map_err(io::Error::other)?;
        if busy != 0 {
            return Err(io::Error::other("live database is busy"));
        }
        conn.close().map_err(|(_, e)| io::Error::other(e))?;
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let file = snapshot_sidecar(db, suffix);
        if file.try_exists()? {
            if exists {
                return Err(io::Error::other(
                    "live SQLite sidecars still present after checkpoint",
                ));
            }
            // Explicit disaster recovery after the DB itself was lost. Keep
            // orphan files for investigation, outside the cleanup namespace.
            fs::rename(&file, snapshot_sidecar(&file, &format!(".orphan.{token}")))?;
        }
    }
    sync_parent(db)
}

fn replace(
    db: &Path,
    dir: &Path,
    source: &Path,
    token: Uuid,
    copy: impl FnOnce(&Path, &Path) -> io::Result<()>,
    swap: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let source = source.canonicalize()?;
    if !source.starts_with(dir.canonicalize()?) || !source.is_file() {
        return Err(io::Error::other("invalid backup location"));
    }
    let temp = staging_path(db, token);
    copy(&source, &temp)?;
    fs::OpenOptions::new().write(true).open(&temp)?.sync_all()?;
    if !backup_is_valid(&temp) {
        return Err(io::Error::other("invalid staged Mariner snapshot"));
    }
    prepare_live_database(db, token)?;
    swap(&temp, db)
}

/// Compatibility entry point. Boot uses the fallible variant to distinguish
/// an unsafe startup from an ordinary rejected restore.
pub fn apply_pending_restore(db: &Path, dir: &Path) -> Option<String> {
    try_apply_pending_restore(db, dir).unwrap_or_else(|e| {
        tracing::error!("restore safety check failed: {e}");
        None
    })
}

pub fn try_apply_pending_restore(db: &Path, dir: &Path) -> io::Result<Option<String>> {
    apply_with(
        db,
        dir,
        |src, dst| fs::copy(src, dst).map(|_| ()),
        |src, dst| fs::rename(src, dst),
        cleanup_claim,
    )
}

pub(super) fn apply_with(
    db: &Path,
    dir: &Path,
    copy: impl FnOnce(&Path, &Path) -> io::Result<()>,
    swap: impl FnOnce(&Path, &Path) -> io::Result<()>,
    cleanup: impl FnOnce(&Path, &Path, Uuid) -> io::Result<()>,
) -> io::Result<Option<String>> {
    // Older versions detached sidecars before the swap. They carry no proof
    // of which database won; attaching them to a restored DB could corrupt it.
    for suffix in ["-wal.restore-old", "-shm.restore-old"] {
        if snapshot_sidecar(db, suffix).try_exists()? {
            return Err(io::Error::other(
                "legacy restore sidecars found; verify their owning database before moving them aside",
            ));
        }
    }
    let marker = dir.join("restore.pending");
    let bytes = match fs::read(&marker) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !db.try_exists()? && dir.try_exists()? {
                for entry in fs::read_dir(dir)? {
                    if entry?.file_name().to_string_lossy().starts_with(CLAIM) {
                        return Err(io::Error::other(
                            "no live database after an interrupted restore; recover the database before startup",
                        ));
                    }
                }
            }
            return Ok(None);
        }
        other => other?,
    };
    let token = Uuid::new_v4();
    let Ok(Authorization::Once { path, id }) = serde_json::from_slice(&bytes) else {
        let quarantine = dir.join(format!("restore.quarantined.{token}"));
        fs::rename(&marker, &quarantine)?;
        sync_parent(&marker)?;
        tracing::error!(
            ?quarantine,
            "legacy or invalid restore request quarantined; request restore again as administrator"
        );
        return Ok(None);
    };
    let claim = dir.join(format!("{CLAIM}{token}"));
    fs::rename(&marker, &claim)?;
    sync_parent(&marker)?;
    let result = replace(db, dir, &path, token, copy, swap);
    let outcome = match result {
        Ok(()) => {
            sync_parent(db)?;
            tracing::warn!(%id, "database restored");
            Some(id.to_string())
        }
        Err(e) => {
            tracing::error!(%id, "restore failed: {e}; request restore again as administrator");
            if !db.try_exists()? {
                return Err(io::Error::other(
                    "restore failed and no live database exists; recover the database before startup",
                ));
            }
            None
        }
    };
    if let Err(e) = cleanup(db, &claim, token) {
        tracing::warn!(?claim, "restore cleanup deferred to scheduled task: {e}");
    }
    Ok(outcome)
}
