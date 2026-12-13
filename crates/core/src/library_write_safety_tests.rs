//! Library-write safety regression test.
//!
//! With default config, scan → probe → enrichment must never create, modify, delete or chmod
//! anything inside a library root: the test seals a temp tree `0o555`, snapshots it, runs the
//! three phases and compares. Root bypasses `0o555`, so non-root runs also assert the seal
//! while the snapshot comparison remains the real proof. Artwork, HLS, trickplay and remux
//! writers are server-owned cache paths covered elsewhere; NFO export has no production caller.

use crate::events::EventBus;
use crate::scanner::ScannerService;
use crate::services::catalog::enrichment::EnrichmentService;
use crate::services::media::probe::{ProbeInput, ProbeService};
use crate::test_support;
use mariner_db::models::LibraryType;
use mariner_db::models::media_item;
use mariner_db::models::media_metadata;
use mariner_providers::gateway::Gateway;
use mariner_providers::{MatchProvider, ProviderError, ProviderMetadata, ProviderSearchResult};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use tempfile::TempDir;

/// One filesystem entry's observable state. atime is excluded: reading a file may update it,
/// and reading is not a write; mtime, size, type and mode catch create/rewrite/rename/chmod.
#[derive(Debug, Clone, PartialEq, Eq)]
struct EntryState {
    is_dir: bool,
    is_file: bool,
    len: u64,
    modified_nanos: u128,
    mode: u32,
}

/// A temp library root that restores writable permissions on drop so `TempDir` can clean up.
struct SealedRoot {
    dir: TempDir,
}

impl SealedRoot {
    fn new() -> Self {
        Self {
            dir: TempDir::new().expect("create temp library root"),
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    /// `chmod 0o555` on the root and every subdirectory, deepest first.
    fn seal(&self) {
        for dir in collect_dirs(self.path()).into_iter().rev() {
            set_mode(&dir, 0o555);
        }
    }
}

impl Drop for SealedRoot {
    fn drop(&mut self) {
        restore_writable(self.path());
    }
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .unwrap_or_else(|e| panic!("chmod {mode:o} {path:?}: {e}"));
}

/// Every directory under `root`, root included, parents before children.
fn collect_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        dirs.push(dir.clone());
        for entry in fs::read_dir(&dir).expect("read dir while collecting") {
            let entry = entry.expect("dir entry");
            if entry.file_type().expect("file type").is_dir() {
                stack.push(entry.path());
            }
        }
    }
    dirs
}

/// Restore `0o755` top-down so unreadable subtrees become traversable again.
fn restore_writable(root: &Path) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o755));
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                stack.push(entry.path());
            }
        }
    }
}

/// Full recursive snapshot of `root`, keyed by path relative to the root (the root is `.`).
fn snapshot(root: &Path) -> BTreeMap<PathBuf, EntryState> {
    let mut out = BTreeMap::new();
    record_entry(&mut out, root, Path::new("."));
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("read dir while snapshotting") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            record_entry(&mut out, &path, &relative);
            if entry.file_type().expect("file type").is_dir() {
                stack.push(path);
            }
        }
    }
    out
}

fn record_entry(out: &mut BTreeMap<PathBuf, EntryState>, path: &Path, key: &Path) {
    let meta = fs::symlink_metadata(path).expect("symlink_metadata");
    let modified_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    out.insert(
        key.to_path_buf(),
        EntryState {
            is_dir: meta.is_dir(),
            is_file: meta.is_file(),
            len: meta.len(),
            modified_nanos,
            mode: meta.permissions().mode() & 0o777,
        },
    );
}

/// Records no side effects: real `ffprobe` only reads, so injecting it keeps the test hermetic.
struct ReadOnlyProbeRunner;

#[async_trait::async_trait]
impl mariner_media::probe::ProbeRunner for ReadOnlyProbeRunner {
    async fn probe(
        &self,
        path: &Path,
    ) -> Result<mariner_media::probe::ProbedTechnicalInfo, mariner_media::probe::ProbeError> {
        assert!(path.exists(), "probe target must still exist");
        Ok(mariner_media::probe::ProbedTechnicalInfo::default())
    }
}

/// A provider that must never run: a co-located NFO makes the resolve path network-free.
struct PanicProvider;

#[async_trait::async_trait]
impl MatchProvider for PanicProvider {
    fn name(&self) -> &'static str {
        "panic"
    }

    async fn search(
        &self,
        _query: &str,
        _media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        panic!("network provider.search must not run when a co-located NFO exists");
    }

    async fn fetch_details(&self, _provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        panic!("network provider.fetch_details must not run when a co-located NFO exists");
    }
}

const EXAMPLE_TITLE_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
    <title>Example Title</title>
    <year>2010</year>
    <plot>A thief who steals corporate secrets through dream-sharing technology.</plot>
</movie>"#;

/// The regression gate: default scan → probe → enrichment leaves a sealed root unchanged.
#[tokio::test]
async fn default_pipeline_writes_nothing_inside_a_read_only_library_root() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();

    // A nested directory, a movie, and a co-located NFO that enrichment consumes.
    let root = SealedRoot::new();
    let nested = root.path().join("Extras");
    fs::create_dir(&nested).expect("create nested dir");
    let media_path = root.path().join("Example Title (2010).mkv");
    fs::write(&media_path, b"not a real video").expect("write media file");
    let nfo_path = root.path().join("Example Title (2010).nfo");
    fs::write(&nfo_path, EXAMPLE_TITLE_NFO).expect("write nfo sidecar");
    fs::write(nested.join("interview.txt"), b"bonus").expect("write nested file");

    let lib = test_support::seed_library(&handle, "Movies", LibraryType::Movie, "").await;

    root.seal();

    // On uid 0 chmod is advisory; the snapshot still catches writes.
    // SAFETY: geteuid takes no arguments, cannot fail, and has no side effects.
    let is_root = unsafe { libc::geteuid() == 0 };
    if is_root {
        eprintln!("note: running as root; 0o555 is not enforced (snapshot still applies)");
    } else {
        let err = fs::File::create(root.path().join(".write-probe"))
            .expect_err("0o555 library root must reject writes for a non-root user");
        assert_eq!(err.kind(), ErrorKind::PermissionDenied);
    }

    let before = snapshot(root.path());

    // Phase 1 — scan the library root.
    let report = ScannerService::new(pool.clone())
        .with_write_actor(handle.clone())
        .scan_library(&lib, root.path())
        .await
        .expect("scan must succeed against a read-only root");
    assert_eq!(report.files_found, 1, "the NFO is not a media extension");
    assert_eq!(report.files_inserted, 1);
    assert!(
        report.issues.is_empty(),
        "scan must not report issues: {:?}",
        report.issues
    );

    let items = media_item::find_by_library_id(&pool, lib.id.clone())
        .await
        .expect("load scanned item");
    assert_eq!(items.len(), 1);
    let item = &items[0];

    // Phase 2 — probe (ffprobe reads only; runner is injected for hermeticity).
    let probe_report = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
        .await
        .with_runner(Arc::new(ReadOnlyProbeRunner))
        .probe_batch(&[ProbeInput {
            library_id: lib.id.clone(),
            item_id: item.id.clone(),
            path: item.path.clone(),
            mtime: item.mtime,
            size: item.size,
        }])
        .await;
    assert_eq!(probe_report.probed, 1, "probe should succeed");
    assert_eq!(probe_report.failed, 0, "probe should not fail");

    // Phase 3 — enrich from the co-located NFO (no network).
    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![Arc::new(PanicProvider)])
        .with_match_providers(LibraryType::Tv, vec![Arc::new(PanicProvider)])
        .with_match_providers(LibraryType::Music, vec![Arc::new(PanicProvider)]);
    let enrichment =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;
    enrichment
        .enrich_item(item.id.clone(), None)
        .await
        .expect("NFO-first enrichment must succeed");

    let meta = media_metadata::find_by_media_item_id(&pool, item.id.clone())
        .await
        .expect("metadata should exist");
    assert_eq!(meta.title, "Example Title", "NFO content was consumed");

    let after = snapshot(root.path());
    assert_eq!(
        after, before,
        "library-write safety violated: the default pipeline modified the library root"
    );
}
