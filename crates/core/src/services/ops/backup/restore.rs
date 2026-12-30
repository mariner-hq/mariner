//! Restore authority lives with the database. Losing the snapshot mount must
//! never hide a request until after the live database accepts newer writes.
use super::{BackupId, backup_is_valid, snapshot_sidecar};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const CLAIM: &str = "restore.consumed.";
const PENDING: &str = "pending";
const REQUEST: &str = "request";
const PREVIOUS: &str = "previous";
const COMMIT: u8 = b'\n';

#[derive(thiserror::Error, Debug)]
pub enum RestoreError {
    #[error("cannot establish durable restore state: {0}")]
    State(#[from] io::Error),
    #[error(
        "legacy SQLite sidecars have uncertain ownership; verify the database and sidecars together before moving them aside"
    )]
    DetachedSidecars,
    #[error(
        "recovery evidence exists but the live database is missing; keep the server stopped, preserve sidecars, and recover a verified snapshot to the configured database path before restarting"
    )]
    MissingDatabase,
    #[error("database replaced; failed to sync its directory: {0}")]
    SwapSync(io::Error),
}

#[derive(Debug, PartialEq, Eq)]
pub enum RestoreOutcome {
    NoRequest,
    Applied(BackupId),
    Rejected(BackupId),
    Quarantined,
}

pub(super) fn state_dir(db: &Path) -> PathBuf {
    snapshot_sidecar(db, ".restore")
}

fn state_exists(state: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(state) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(io::Error::other(
            "restore state must be a local directory, not a link or file",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn prepare_state(state: &Path) -> io::Result<()> {
    if !state_exists(state)? {
        // Refuse scheduling before creating persistent state on filesystems
        // that cannot guarantee durable directory operations.
        sync_parent(state)?;
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        if let Err(e) = builder.create(state)
            && (e.kind() != io::ErrorKind::AlreadyExists || !state_exists(state)?)
        {
            return Err(e);
        }
    }
    sync_parent(state)
}

#[derive(serde::Serialize, serde::Deserialize)]
enum Authorization {
    Once { path: PathBuf, id: BackupId },
}

pub(super) fn sync_parent(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::File::open(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?
    .sync_all()?;
    #[cfg(not(unix))]
    return Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("cannot durably sync {}", path.display()),
    ));
    #[cfg(unix)]
    Ok(())
}

pub(super) fn authorize(db: &Path, path: &Path, id: &BackupId) -> Result<(), super::BackupError> {
    let state = state_dir(db);
    prepare_state(&state)?;
    publish(&state, path, id, sync_parent)?;
    Ok(())
}

fn publish(
    state: &Path,
    path: &Path,
    id: &BackupId,
    sync: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    // Serialize the rename and commit byte. Boot is the only reader, before
    // requests are served; the scheduled sweeper never touches either file.
    static PUBLICATION: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = PUBLICATION
        .lock()
        .map_err(|_| io::Error::other("restore scheduling interrupted"))?;
    let marker = state.join(PENDING);
    let temp = state.join(REQUEST);
    let previous = state.join(PREVIOUS);
    // Only the pending name is authoritative. A failed second publication
    // can restore the earlier complete request without reserializing it.
    remove_if_present(&previous)?;
    let replacing = marker.try_exists()?;
    if replacing {
        fs::hard_link(&marker, &previous)?;
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut published = false;
    let mut file = options.open(&temp)?;
    let result = (|| {
        let request = Authorization::Once {
            path: path.to_owned(),
            id: id.clone(),
        };
        file.write_all(&serde_json::to_vec(&request)?)?;
        file.sync_all()?;
        fs::rename(&temp, &marker)?;
        published = true;
        // A crash before the rename is durable must not activate a partially
        // published request. Only append the commit byte after directory sync.
        sync(&marker)?;
        file.write_all(&[COMMIT])?;
        if let Err(e) = file.sync_all() {
            file.set_len(0)?;
            file.sync_all()?;
            return Err(e);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
        if published && replacing {
            fs::rename(&previous, &marker)?;
            sync_parent(&marker)?;
        }
    }
    if replacing && let Err(e) = remove_if_present(&previous) {
        tracing::warn!("cleanup of superseded restore request deferred to boot: {e}");
    }
    result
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
fn cleanup_restores(db: &Path) -> io::Result<usize> {
    let state = state_dir(db);
    if !state_exists(&state)? {
        return Ok(0);
    }
    let entries = fs::read_dir(state)?;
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

#[derive(Clone)]
pub struct RestoreCleanup {
    db: PathBuf,
}

impl RestoreCleanup {
    pub fn new(db: PathBuf) -> Self {
        Self { db }
    }

    pub async fn run(self) -> Result<usize, super::BackupError> {
        tokio::task::spawn_blocking(move || cleanup_restores(&self.db))
            .await
            .map_err(|e| super::BackupError::RestoreFailed(e.to_string()))?
            .map_err(Into::into)
    }
}

/// Let SQLite recover/checkpoint its own committed pages before the swap.
/// A crash can then leave only an intact old database or an intact new one;
/// there is no interval with the old DB detached from its WAL.
fn prepare_live_database(db: &Path, token: Uuid) -> io::Result<()> {
    let exists = db.try_exists()?;
    if exists {
        mariner_db::maintenance::checkpoint_before_restore(db).map_err(io::Error::other)?;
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
    match try_apply_pending_restore(db, dir) {
        Ok(RestoreOutcome::Applied(id)) => Some(id.to_string()),
        Ok(_) => None,
        Err(e) => {
            tracing::error!("restore safety check failed: {e}");
            None
        }
    }
}

pub fn try_apply_pending_restore(db: &Path, dir: &Path) -> Result<RestoreOutcome, RestoreError> {
    apply_with(
        db,
        dir,
        |src, dst| fs::copy(src, dst).map(|_| ()),
        |src, dst| fs::rename(src, dst),
        cleanup_claim,
        sync_parent,
    )
}

fn quarantine_legacy(db: &Path, dir: &Path) -> Result<bool, RestoreError> {
    let legacy = dir.join("restore.pending");
    match legacy.try_exists() {
        Ok(false) => {
            if !db.try_exists()? && dir.try_exists()? {
                for entry in fs::read_dir(dir)? {
                    let name = entry?.file_name();
                    let name = name.to_string_lossy();
                    if name.starts_with("restore.quarantined.") || name.starts_with(CLAIM) {
                        prepare_state(&state_dir(db))?;
                        return Err(RestoreError::MissingDatabase);
                    }
                }
            }
            return Ok(false);
        }
        Err(e) if db.try_exists()? => {
            tracing::warn!(
                "legacy restore marker cannot be checked and will never be applied: {e}"
            );
            return Ok(false);
        }
        Err(e) => return Err(e.into()),
        Ok(true) => {}
    }
    // Keep a local recovery signal even if the backup mount disappears.
    if !db.try_exists()? {
        let state = state_dir(db);
        prepare_state(&state)?;
    }
    let quarantine = dir.join(format!("restore.quarantined.{}", Uuid::new_v4()));
    if let Err(e) = fs::rename(&legacy, &quarantine).and_then(|_| sync_parent(&legacy)) {
        tracing::warn!("legacy marker ignored; could not move it to quarantine: {e}");
    }
    tracing::error!("legacy restore request ignored; request restore again as administrator");
    Ok(true)
}

pub(super) fn apply_with(
    db: &Path,
    dir: &Path,
    copy: impl FnOnce(&Path, &Path) -> io::Result<()>,
    swap: impl FnOnce(&Path, &Path) -> io::Result<()>,
    cleanup: impl FnOnce(&Path, &Path, Uuid) -> io::Result<()>,
    sync: impl Fn(&Path) -> io::Result<()>,
) -> Result<RestoreOutcome, RestoreError> {
    // Older versions detached sidecars before the swap. They carry no proof
    // of which database won; attaching them to a restored DB could corrupt it.
    for suffix in ["-wal.restore-old", "-shm.restore-old"] {
        if snapshot_sidecar(db, suffix).try_exists()? {
            return Err(RestoreError::DetachedSidecars);
        }
    }
    let state = state_dir(db);
    let marker = state.join(PENDING);
    let existing = state_exists(&state)?;
    if existing {
        // Only boot may discard a publisher's abandoned temporary file.
        for name in [REQUEST, PREVIOUS] {
            if let Err(e) = remove_if_present(&state.join(name)) {
                tracing::warn!("could not remove interrupted restore request: {e}");
            }
        }
    }
    if !existing || !marker.try_exists()? {
        let legacy = quarantine_legacy(db, dir)?;
        if !db.try_exists()? {
            if existing || legacy {
                return Err(RestoreError::MissingDatabase);
            }
            for suffix in ["-wal", "-shm", "-journal"] {
                if snapshot_sidecar(db, suffix).try_exists()? {
                    return Err(RestoreError::MissingDatabase);
                }
            }
        }
        if existing {
            // Retry interrupted consumption and swap barriers before writes.
            sync(&marker)?;
            sync(db)?;
        }
        return Ok(if legacy {
            RestoreOutcome::Quarantined
        } else {
            RestoreOutcome::NoRequest
        });
    }
    let token = Uuid::new_v4();
    let claim = state.join(format!("{CLAIM}{token}"));
    fs::rename(&marker, &claim)?;
    sync(&marker)?;
    let bytes = fs::read(&claim)?;
    let Some(Authorization::Once { path, id }) = bytes
        .strip_suffix(&[COMMIT])
        .and_then(|data| serde_json::from_slice(data).ok())
    else {
        fs::rename(&claim, state.join(format!("quarantined.{token}")))?;
        if !db.try_exists()? {
            return Err(RestoreError::MissingDatabase);
        }
        tracing::error!(
            "incomplete restore request quarantined; request restore again as administrator"
        );
        return Ok(RestoreOutcome::Quarantined);
    };
    let result = replace(db, dir, &path, token, copy, swap);
    let outcome = match result {
        Ok(()) => {
            sync(db).map_err(RestoreError::SwapSync)?;
            tracing::warn!(%id, "database restored");
            RestoreOutcome::Applied(id)
        }
        Err(e) => {
            tracing::error!(%id, "restore failed: {e}; request restore again as administrator");
            if !db.try_exists()? {
                return Err(RestoreError::MissingDatabase);
            }
            RestoreOutcome::Rejected(id)
        }
    };
    if let Err(e) = cleanup(db, &claim, token) {
        tracing::warn!(?claim, "restore cleanup deferred to scheduled task: {e}");
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_database_after_legacy_quarantine_never_bootstraps_even_if_storage_disappears() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("live.db");
        let dir = temp.path().join("backups");
        fs::create_dir(&dir).unwrap();
        assert_eq!(
            try_apply_pending_restore(&db, &dir).unwrap(),
            RestoreOutcome::NoRequest
        );
        fs::write(dir.join("restore.pending"), "old.db\nlegacy-id").unwrap();
        for _ in 0..2 {
            assert!(matches!(
                try_apply_pending_restore(&db, &dir),
                Err(RestoreError::MissingDatabase)
            ));
            assert!(!db.exists());
        }
        fs::rename(&dir, temp.path().join("offline")).unwrap();
        assert!(matches!(
            try_apply_pending_restore(&db, &dir),
            Err(RestoreError::MissingDatabase)
        ));
        fs::write(&db, "operator recovered").unwrap();
        assert_eq!(
            try_apply_pending_restore(&db, &dir).unwrap(),
            RestoreOutcome::NoRequest
        );
    }

    #[test]
    fn failed_second_publication_preserves_previous_authorization() {
        let temp = tempfile::tempdir().unwrap();
        let state = temp.path();
        let path = state.join("snapshot.db");
        publish(state, &path, &BackupId::new(), sync_parent).unwrap();
        let original = fs::read(state.join(PENDING)).unwrap();
        assert!(
            publish(state, &path, &BackupId::new(), |_| Err(io::Error::other(
                "sync failed"
            )))
            .is_err()
        );
        assert_eq!(fs::read(state.join(PENDING)).unwrap(), original);
    }

    #[test]
    fn unsynced_publication_is_inert_and_boot_cleans_abandoned_request() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("live.db");
        fs::write(&db, "existing").unwrap();
        let state = state_dir(&db);
        prepare_state(&state).unwrap();
        assert!(
            publish(&state, &db, &BackupId::new(), |_| Err(io::Error::other(
                "sync failed"
            )))
            .is_err()
        );
        let abandoned = state.join(REQUEST);
        fs::write(&abandoned, "partial").unwrap();
        assert_eq!(
            try_apply_pending_restore(&db, temp.path()).unwrap(),
            RestoreOutcome::Quarantined
        );
        assert!(!abandoned.exists());
        assert_eq!(fs::read(&db).unwrap(), b"existing");
        assert_eq!(
            try_apply_pending_restore(&db, temp.path()).unwrap(),
            RestoreOutcome::NoRequest
        );
    }
}
