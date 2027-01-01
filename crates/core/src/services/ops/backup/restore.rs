//! Restore authority lives with the database. Losing the snapshot mount must
//! never hide a request until after the live database accepts newer writes.
use super::{BackupId, snapshot_sidecar};
use mariner_db::maintenance::{RestoreCheckError, check_mariner_schema, check_snapshot};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const CLAIM: &str = "restore.consumed.";
const PENDING: &str = "pending";
const OWNER: &str = ".mariner-restore-v1";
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
        "pending restore has no ownership record; keep the server stopped and move the entire restore directory aside intact before restarting and requesting a fresh restore"
    )]
    MissingOwner,
    #[error(
        "recovery evidence exists but the live database is missing or invalid; keep the server stopped, preserve the database and sidecars, and recover a verified snapshot to the configured database path before restarting"
    )]
    MissingDatabase,
    #[error(
        "cannot verify live database: {0}; keep the server stopped and preserve the database and sidecars for recovery"
    )]
    InvalidDatabase(#[source] RestoreCheckError),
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

/// Never adopt an existing directory merely because it has the expected name.
fn state_owner(state: &Path) -> io::Result<Option<Uuid>> {
    match fs::symlink_metadata(state) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(io::Error::other("restore state must be a local directory")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    let owner = state.join(OWNER);
    match fs::symlink_metadata(&owner) {
        Ok(meta) if meta.is_file() && meta.len() == 36 => {}
        Ok(_) => return Err(io::Error::other("invalid restore ownership record")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    Uuid::parse_str(&fs::read_to_string(owner)?)
        .map(Some)
        .map_err(io::Error::other)
}

pub(super) fn prepare_state(state: &Path) -> io::Result<Uuid> {
    if let Some(owner) = state_owner(state)? {
        return Ok(owner);
    }
    // Refuse scheduling before creating persistent state on filesystems
    // that cannot guarantee durable directory operations.
    sync_parent(state)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(state)?;
    let owner = Uuid::new_v4();
    let path = state.join(OWNER);
    let mut file = fs::File::create_new(&path)?;
    file.write_all(owner.to_string().as_bytes())?;
    file.sync_all()?;
    sync_parent(&path)?;
    sync_parent(state)?;
    Ok(owner)
}

#[derive(serde::Serialize, serde::Deserialize)]
enum Authorization {
    Once {
        path: PathBuf,
        id: BackupId,
        // Older requests can be consumed safely, but cannot authorize a swap.
        sha256: Option<[u8; 32]>,
    },
}

fn snapshot_digest(path: &Path) -> io::Result<[u8; 32]> {
    let mut digest = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut digest)?;
    Ok(digest.finalize().into())
}

impl Authorization {
    fn snapshot(path: &Path, id: &BackupId) -> io::Result<Self> {
        Ok(Self::Once {
            path: path.to_owned(),
            id: id.clone(),
            sha256: Some(snapshot_digest(path)?),
        })
    }
}

/// One atomic rename publishes both sides of the transition. Until the
/// commit byte lands, the last confirmed request remains authoritative.
#[derive(serde::Serialize, serde::Deserialize)]
struct Publication {
    owner: [u8; 16],
    previous: Option<Authorization>,
    next: Authorization,
}

/// Inspect without adopting the directory. An unrelated operator file may
/// share the name, so bound the read and never follow a link.
fn pending_publication(path: &Path) -> io::Result<Option<(Publication, bool)>> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(io::Error::other("unexpected restore file type")),
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_PUBLICATION + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PUBLICATION {
        return Err(io::Error::other("oversized restore record"));
    }
    let publication = serde_json::from_slice(&bytes)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some((publication, bytes.last() == Some(&COMMIT))))
}

// Two escaped paths, backup IDs and the directory identifier.
const MAX_PUBLICATION: u64 = 1024 * 1024;

fn read_publication(path: &Path, owner: Uuid) -> io::Result<Option<Authorization>> {
    let Some(record) = pending_publication(path)? else {
        return Err(io::Error::other("restore record disappeared"));
    };
    verified_request(record, owner)
}

fn verified_request(
    (publication, committed): (Publication, bool),
    owner: Uuid,
) -> io::Result<Option<Authorization>> {
    if publication.owner != *owner.as_bytes() {
        return Err(io::Error::other(
            "restore request belongs to a different directory",
        ));
    }
    Ok(if committed {
        Some(publication.next)
    } else {
        publication.previous
    })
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
    // Pin the bytes before validation, outside the publication lock. Boot
    // independently checks both identity and validity on the staged copy.
    let request = Authorization::snapshot(path, id)?;
    check_snapshot(path).map_err(|error| {
        super::BackupError::RestoreFailed(format!("cannot verify backup: {error}"))
    })?;
    publish(&state_dir(db), request, sync_parent)?;
    Ok(())
}

fn publish(
    state: &Path,
    next: Authorization,
    sync: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    // Serialize the rename and commit byte. Boot is the only reader, before
    // requests are served; the scheduled sweeper never touches either file.
    static PUBLICATION: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = PUBLICATION
        .lock()
        .map_err(|_| io::Error::other("restore scheduling interrupted"))?;
    let owner = prepare_state(state)?;
    let marker = state.join(PENDING);
    let temp = state.join(format!("request.{owner}"));
    let previous = match fs::symlink_metadata(&marker) {
        Ok(_) => read_publication(&marker, owner)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let result = (|| {
        let publication = Publication {
            owner: *owner.as_bytes(),
            previous,
            next,
        };
        let bytes = serde_json::to_vec(&publication)?;
        if bytes.len() as u64 >= MAX_PUBLICATION {
            return Err(io::Error::other("oversized restore record"));
        }
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temp, &marker)?;
        // A crash before the rename is durable must not activate a partially
        // published request. Only append the commit byte after directory sync.
        sync(&marker)?;
        file.write_all(&[COMMIT])?;
        if let Err(e) = file.sync_all() {
            file.set_len(bytes.len() as u64)?;
            file.sync_all()?;
            return Err(e);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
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
    let Some(owner) = state_owner(&state)? else {
        return Ok(0);
    };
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
        if !matches!(read_publication(&entry.path(), owner), Ok(Some(_))) {
            tracing::warn!(path = ?entry.path(), "preserving unverified restore receipt");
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
    request: &Authorization,
    token: Uuid,
    copy: impl FnOnce(&Path, &Path) -> io::Result<()>,
    swap: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let Authorization::Once { path, sha256, .. } = request;
    let expected =
        sha256.ok_or_else(|| io::Error::other("restore request lacks snapshot digest"))?;
    let source = path.canonicalize()?;
    if !source.starts_with(dir.canonicalize()?) || !source.is_file() {
        return Err(io::Error::other("invalid backup location"));
    }
    let temp = staging_path(db, token);
    copy(&source, &temp)?;
    if snapshot_digest(&temp)? != expected {
        return Err(io::Error::other(
            "staged snapshot differs from authorized backup",
        ));
    }
    fs::OpenOptions::new().write(true).open(&temp)?.sync_all()?;
    check_snapshot(&temp).map_err(io::Error::other)?;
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
            if (!db.try_exists()? || fs::metadata(db)?.len() == 0) && dir.try_exists()? {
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
    if let Err(error) = check_mariner_schema(db) {
        tracing::warn!(%error, "preserving local recovery evidence");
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

fn require_live_database(db: &Path) -> Result<(), RestoreError> {
    check_mariner_schema(db).map_err(|error| match error {
        RestoreCheckError::Missing => RestoreError::MissingDatabase,
        other => RestoreError::InvalidDatabase(other),
    })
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
    let owner = state_owner(&state)?;
    if let Some(owner) = owner {
        // Only boot may discard a publisher's abandoned temporary file.
        if let Err(e) = remove_if_present(&state.join(format!("request.{owner}"))) {
            tracing::warn!("could not remove interrupted restore request: {e}");
        }
    }
    let pending_owner = match (owner, pending_publication(&marker)) {
        (None, Ok(Some(_))) => return Err(RestoreError::MissingOwner),
        (None, Err(e)) if e.kind() == io::ErrorKind::InvalidData => None,
        (_, Err(e)) => return Err(e.into()),
        (_, Ok(None)) => None,
        (Some(owner), Ok(Some(record))) => Some((owner, record)),
    };
    let Some((owner, record)) = pending_owner else {
        let legacy = quarantine_legacy(db, dir)?;
        if state.try_exists()? || legacy {
            require_live_database(db)?;
        }
        if !db.try_exists()? || fs::metadata(db)?.len() == 0 {
            for suffix in ["-wal", "-shm", "-journal"] {
                if snapshot_sidecar(db, suffix).try_exists()? {
                    return Err(RestoreError::MissingDatabase);
                }
            }
        }
        if owner.is_some() {
            // Retry interrupted consumption and swap barriers before writes.
            sync(&marker)?;
            sync(db)?;
        }
        return Ok(if legacy {
            RestoreOutcome::Quarantined
        } else {
            RestoreOutcome::NoRequest
        });
    };
    let request = verified_request(record, owner)?;
    let token = Uuid::new_v4();
    let claim = state.join(format!("{CLAIM}{token}"));
    fs::rename(&marker, &claim)?;
    sync(&marker)?;
    let Some(request) = request else {
        fs::rename(&claim, state.join(format!("quarantined.{token}")))?;
        require_live_database(db)?;
        tracing::error!(
            "incomplete restore request quarantined; request restore again as administrator"
        );
        return Ok(RestoreOutcome::Quarantined);
    };
    let result = replace(db, dir, &request, token, copy, swap);
    let Authorization::Once { id, .. } = request;
    let outcome = match result {
        Ok(()) => {
            sync(db).map_err(RestoreError::SwapSync)?;
            tracing::warn!(%id, "database restored");
            RestoreOutcome::Applied(id)
        }
        Err(e) => {
            tracing::error!(%id, "restore failed: {e}; request restore again as administrator");
            require_live_database(db)?;
            RestoreOutcome::Rejected(id)
        }
    };
    if let Err(e) = cleanup(db, &claim, token) {
        tracing::warn!(?claim, "restore cleanup deferred to scheduled task: {e}");
    }
    Ok(outcome)
}

#[cfg(test)]
pub(crate) fn seed_interrupted_restore(db: &Path) -> (PathBuf, PathBuf) {
    let token = Uuid::new_v4();
    let state = state_dir(db);
    publish(
        &state,
        Authorization::Once {
            path: db.with_extension("snapshot"),
            id: BackupId::new(),
            sha256: Some([0; 32]),
        },
        sync_parent,
    )
    .unwrap();
    let receipt = state.join(format!("{CLAIM}{token}"));
    fs::rename(state.join(PENDING), &receipt).unwrap();
    (receipt, staging_path(db, token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn missing_database_after_legacy_quarantine_never_bootstraps_even_if_storage_disappears()
    {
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
        fs::write(&db, []).unwrap();
        assert!(matches!(
            try_apply_pending_restore(&db, &dir),
            Err(RestoreError::MissingDatabase)
        ));
        assert_eq!(fs::metadata(&db).unwrap().len(), 0);
        fs::write(&db, "corrupt").unwrap();
        let error = try_apply_pending_restore(&db, &dir).unwrap_err();
        assert!(error.to_string().contains("not a database"), "{error}");
        assert_eq!(fs::read(&db).unwrap(), b"corrupt");
        let recovered = crate::test_support::test_db().await;
        fs::remove_file(&db).unwrap();
        super::super::backup_db_to(&recovered.db_path(), &db).unwrap();
        assert_eq!(
            try_apply_pending_restore(&db, &dir).unwrap(),
            RestoreOutcome::NoRequest
        );
    }

    #[tokio::test]
    async fn request_without_digest_is_consumed_without_replacing_live_data() {
        let dir = tempfile::tempdir().unwrap();
        let mut live = crate::test_support::test_db().await;
        live.shutdown().await;
        let db = live.db_path();
        let path = dir.path().join("snapshot.db");
        super::super::backup_db_to(&db, &path).unwrap();
        let state = state_dir(&db);
        let id = BackupId::new();
        let owner = prepare_state(&state).unwrap();
        let old = serde_json::json!({
            "owner": owner.as_bytes(),
            "previous": null,
            "next": {"Once": {"path": path, "id": id}}
        });
        fs::write(state.join(PENDING), format!("{old}\n")).unwrap();
        assert_eq!(
            try_apply_pending_restore(&db, dir.path()).unwrap(),
            RestoreOutcome::Rejected(id.clone())
        );
        assert_eq!(
            try_apply_pending_restore(&db, dir.path()).unwrap(),
            RestoreOutcome::NoRequest
        );
        authorize(&db, &path, &id).unwrap();
        assert_eq!(
            try_apply_pending_restore(&db, dir.path()).unwrap(),
            RestoreOutcome::Applied(id)
        );
    }

    #[tokio::test]
    async fn failed_second_publication_preserves_previous_authorization() {
        let temp = tempfile::tempdir().unwrap();
        let source = crate::test_support::test_db().await;
        let path = temp.path().join("snapshot.db");
        super::super::backup_db_to(&source.db_path(), &path).unwrap();
        let db = temp.path().join("live.db");
        let state = state_dir(&db);
        let original = BackupId::new();
        authorize(&db, &path, &original).unwrap();
        assert!(
            publish(
                &state,
                Authorization::snapshot(&path, &BackupId::new()).unwrap(),
                |_| Err(io::Error::other("sync failed"))
            )
            .is_err()
        );
        // The uncommitted record is exactly what a crash between rename
        // and commit would leave on disk. A second boot must not replay it.
        assert_eq!(
            try_apply_pending_restore(&db, temp.path()).unwrap(),
            RestoreOutcome::Applied(original)
        );
        assert_eq!(
            try_apply_pending_restore(&db, temp.path()).unwrap(),
            RestoreOutcome::NoRequest
        );
    }

    #[tokio::test]
    async fn unsynced_publication_is_inert_and_boot_cleans_abandoned_request() {
        let temp = tempfile::tempdir().unwrap();
        let mut live = crate::test_support::test_db().await;
        live.shutdown().await;
        let db = live.db_path();
        let state = state_dir(&db);
        let owner = prepare_state(&state).unwrap();
        assert!(
            publish(
                &state,
                Authorization::snapshot(&db, &BackupId::new()).unwrap(),
                |_| Err(io::Error::other("sync failed"))
            )
            .is_err()
        );
        let abandoned = state.join(format!("request.{owner}"));
        fs::write(&abandoned, "partial").unwrap();
        assert_eq!(
            try_apply_pending_restore(&db, temp.path()).unwrap(),
            RestoreOutcome::Quarantined
        );
        assert!(!abandoned.exists());
        check_mariner_schema(&db).unwrap();
        assert_eq!(
            try_apply_pending_restore(&db, temp.path()).unwrap(),
            RestoreOutcome::NoRequest
        );
    }

    #[tokio::test]
    async fn missing_owner_blocks_writes_until_restore_directory_is_set_aside() {
        let mut live = crate::test_support::test_db().await;
        live.shutdown().await;
        let db = live.db_path();
        let state = state_dir(&db);
        let dir = tempfile::tempdir().unwrap();
        let snapshot = dir.path().join("snapshot.db");
        super::super::backup_db_to(&db, &snapshot).unwrap();
        authorize(&db, &snapshot, &BackupId::new()).unwrap();
        let owner = state.join(OWNER);
        let saved = state.join("held");
        let pending = state.join(PENDING);
        let original = fs::read(&pending).unwrap();
        fs::rename(&owner, &saved).unwrap();
        for _ in 0..2 {
            assert!(matches!(
                try_apply_pending_restore(&db, dir.path()),
                Err(RestoreError::MissingOwner)
            ));
            assert_eq!(fs::read(&pending).unwrap(), original);
            assert!(!owner.exists());
        }
        fs::rename(&state, state.with_added_extension("preserved")).unwrap();
        assert_eq!(
            try_apply_pending_restore(&db, dir.path()).unwrap(),
            RestoreOutcome::NoRequest
        );
        authorize(&db, &snapshot, &BackupId::new()).unwrap();
    }

    #[tokio::test]
    async fn unowned_restore_directory_is_never_adopted_or_cleaned() {
        let mut live = crate::test_support::test_db().await;
        live.shutdown().await;
        let db = live.db_path();
        let state = state_dir(&db);
        fs::create_dir(&state).unwrap();
        let receipt = format!("{CLAIM}{}", Uuid::new_v4());
        let names = ["request", "previous", PENDING, receipt.as_str()];
        for name in names {
            fs::write(state.join(name), "operator data").unwrap();
        }
        assert_eq!(
            try_apply_pending_restore(&db, &state).unwrap(),
            RestoreOutcome::NoRequest
        );
        assert!(authorize(&db, &db, &BackupId::new()).is_err());
        assert_eq!(cleanup_restores(&db).unwrap(), 0);
        for name in names {
            assert_eq!(fs::read(state.join(name)).unwrap(), b"operator data");
        }
        assert!(!state.join(OWNER).exists());
    }
}
