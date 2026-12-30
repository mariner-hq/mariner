//! Filesystem scanner engine — walks library root paths and populates `media_items`.
//!
//! First scan inserts new files; rescans add change detection, missing-file marking and
//! reappearance detection. All filesystem I/O is `tokio::fs`, so it is safe to call from
//! HTTP handlers and from `mariner-bench`'s `tokio::main`.

use crate::events::{EventBus, LibraryScanned, ScanWalkProgress};
use crate::scanner::walker;
use crate::{ItemId, LibraryId, SeasonId};
use mariner_db::models::media_item::{
    NewMediaItem, NewScanCollision, RelinkCandidate, RelinkMediaItem, ScanItemUpdate,
};
use mariner_db::models::{Library, LibraryType, ScanPreload};
use mariner_db::write_actor::WriteActorHandle;
use mariner_naming::parse_filename;
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use thiserror::Error;

#[cfg(test)]
use crate::events::{DomainEvent, EventSubscriber};
#[cfg(test)]
use async_trait::async_trait;
#[cfg(test)]
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Errors from the scanner engine.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScanError {
    #[error("invalid path for library '{library_name}': {path} is {reason}")]
    InvalidLibraryPath {
        library_name: String,
        path: String,
        reason: String,
    },
    #[error("database error: {0}")]
    DatabaseError(String),
    #[error("filesystem error: {0}")]
    FsError(String),
    #[error("scan cancelled")]
    Cancelled,
}

/// A single recoverable issue encountered during a scan.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanIssue {
    /// Filesystem path (or directory) that triggered the issue.
    pub path: String,
    /// Human-readable description of the failure.
    pub message: String,
}

/// Summary of a library scan operation.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanReport {
    /// Files on disk whose extension matches the library type.
    pub files_found: usize,
    /// New `media_items` rows inserted.
    pub files_inserted: usize,
    /// Known files whose size and mtime are unchanged.
    pub files_skipped: usize,
    /// Known files whose size or mtime changed (updated in place).
    pub files_updated: usize,
    /// Known files no longer on disk; `missing_since` is set, never deleted.
    pub files_marked_missing: usize,
    /// Previously missing files found again; `missing_since` is cleared.
    pub files_reappeared: usize,
    /// Missing rows relinked onto renamed/moved files, preserving item identity.
    pub files_relinked: usize,
    /// Per-file issues collected during the walk; one issue never aborts the scan.
    pub issues: Vec<ScanIssue>,
}

/// The current Unix time in seconds, or `ScanError::DatabaseError` if the clock is
/// before the epoch. Duplicates `crate::util::now_secs` to keep this module's own
/// `ScanError` domain instead of coupling the two for one helper.
fn now_secs() -> Result<i64, ScanError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .map_err(|e| ScanError::DatabaseError(format!("system clock error: {e}")))
}

/// Normalize a show title for case-insensitive dedup.
fn normalize_name(s: &str) -> String {
    mariner_types::normalize_name(s)
}

/// The `(season_id, episode_number)` a TV path parses to, if it resolves to a
/// scaffolded season.
type TvBinding = (Option<SeasonId>, Option<i64>);

#[derive(Debug, Clone)]
struct SlotConflict {
    winner_item_id: ItemId,
    winner_path: String,
    season_id: SeasonId,
    episode_number: i64,
}

fn tv_binding(path: &str, tv_seasons: &HashMap<(String, i64), SeasonId>) -> TvBinding {
    parse_filename(Path::new(path), &LibraryType::Tv)
        .and_then(|parsed| {
            let key = (normalize_name(&parsed.title), parsed.season?);
            tv_seasons
                .get(&key)
                .map(|sid| (Some(sid.clone()), parsed.episodes.first().copied()))
        })
        .unwrap_or((None, None))
}

fn collision_issue(report: &mut ScanReport, loser_path: &str, winner_path: &str) {
    report.issues.push(ScanIssue {
        path: loser_path.to_owned(),
        message: format!(
            "episode collision: {loser_path} conflicts with {winner_path} for the same season/episode slot"
        ),
    });
}

fn add_collision(
    collisions: &mut Vec<NewScanCollision>,
    library_id: &LibraryId,
    winner_item_id: ItemId,
    loser_path: &str,
    season_id: &SeasonId,
    episode_number: i64,
    now: i64,
) {
    collisions.push(NewScanCollision {
        library_id: library_id.clone(),
        winner_item_id,
        loser_path: loser_path.to_owned(),
        season_id: season_id.clone(),
        episode_number,
        created_at: now,
        updated_at: now,
    });
}

// ---------------------------------------------------------------------------
// Preload
// ---------------------------------------------------------------------------

/// Preload the library's existing rows into a `HashMap<String, ScanPreload>` keyed by
/// path, so the walk does not issue one `SELECT` per file.
async fn preload_scan_data(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<HashMap<String, ScanPreload>, ScanError> {
    let rows = mariner_db::models::media_item::find_scan_preload_by_library_id(pool, library_id)
        .await
        .map_err(|e| ScanError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().map(|r| (r.path.clone(), r)).collect())
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// The scanner engine — owns the database pool and drives the two-phase filesystem scan.
/// Successful scans publish [`LibraryScanned`] so unrelated concerns can react.
#[derive(Clone)]
pub struct ScannerService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    events: EventBus,
    #[cfg(test)]
    fault: Option<walker::WalkFault>,
}

impl ScannerService {
    /// Create a scanner backed by the given pool and an **empty** event bus: published
    /// events are silently discarded. Call [`Self::with_write_actor`] before scanning.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            events: EventBus::new(),
            #[cfg(test)]
            fault: None,
        }
    }

    /// Create a scanner that publishes domain events to the given bus.
    pub fn with_event_bus(pool: SqlitePool, events: EventBus) -> Self {
        Self {
            pool,
            write_actor: None,
            events,
            #[cfg(test)]
            fault: None,
        }
    }

    /// Attach a WriteActor handle — all writes route through the actor.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Parse TV filenames and scaffold `tv_shows`/`tv_seasons` rows, returning
    /// (show title, season) → `SeasonId` so items can carry their `season_id` at insert.
    async fn scaffold_tv_hierarchy(
        &self,
        library_id: LibraryId,
        scanned_files: &[crate::scanner::walker::ScannedFile],
    ) -> Result<HashMap<(String, i64), SeasonId>, ScanError> {
        // Dedup on the normalized title; store the original case for provider search and UI.
        let mut seen: HashSet<(String, i64)> = HashSet::new();
        let mut entries: Vec<(String, i64, String)> = Vec::new();
        for sf in scanned_files {
            if let Some(parsed) = parse_filename(Path::new(&sf.db_path), &LibraryType::Tv)
                && let Some(season_num) = parsed.season
            {
                let key = (normalize_name(&parsed.title), season_num);
                if seen.insert(key.clone()) {
                    entries.push((key.0, season_num, parsed.title.clone()));
                }
            }
        }

        if entries.is_empty() {
            return Ok(HashMap::new());
        }

        // Find-or-insert of shows/seasons runs atomically inside the actor.
        let wa = self.write_actor.as_ref().ok_or_else(|| {
            ScanError::DatabaseError(
                "write_actor not set — call with_write_actor() before running a scan".into(),
            )
        })?;

        wa.scaffold_tv_hierarchy(library_id, entries)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))
    }

    /// Scan a library's root path, inserting new files and detecting changes.
    /// Convenience wrapper over [`Self::scan_library_with_progress`] with no progress reporting.
    pub async fn scan_library(
        &self,
        library: &Library,
        root_path: &Path,
    ) -> Result<ScanReport, ScanError> {
        let cancel = AtomicBool::new(false);
        self.scan_library_with_progress_cancellable(library, root_path, &cancel, |_| {})
            .await
    }

    /// Scan a library's root path, calling `on_progress` with the cumulative file count at
    /// most every 100 files (never for skipped files, so the cost is bounded).
    pub async fn scan_library_with_progress<F>(
        &self,
        library: &Library,
        root_path: &Path,
        on_progress: F,
    ) -> Result<ScanReport, ScanError>
    where
        F: FnMut(ScanWalkProgress) + Send + 'static,
    {
        let cancel = AtomicBool::new(false);
        self.scan_library_with_progress_cancellable(library, root_path, &cancel, on_progress)
            .await
    }

    /// Two phases: walk the filesystem into an in-memory buffer, then apply that buffer to
    /// the preloaded DB state in batched write-actor commands inside one transaction. This
    /// decouples filesystem I/O from database I/O and avoids the per-row fsync that
    /// dominated first-scan time.
    ///
    /// Rescans skip files with unchanged size/mtime, update changed ones in place without
    /// touching `media_metadata`, relink moved/renamed rows by filesystem identity, set
    /// `missing_since` on vanished files instead of deleting them, and clear it when they
    /// reappear. Cancellation mid-walk returns without any DB mutation. One unreadable path
    /// never aborts the scan.
    pub async fn scan_library_with_progress_cancellable<F>(
        &self,
        library: &Library,
        root_path: &Path,
        cancel: &AtomicBool,
        mut on_progress: F,
    ) -> Result<ScanReport, ScanError>
    where
        F: FnMut(ScanWalkProgress) + Send + 'static,
    {
        // Validate the root path — `is_dir` already implies existence.
        if !root_path.is_dir() {
            let reason = if root_path.exists() {
                "not a directory"
            } else {
                "does not exist"
            };
            return Err(ScanError::InvalidLibraryPath {
                // Clone is fine on this error path.
                library_name: library.name.clone(),
                path: root_path.to_string_lossy().to_string(),
                reason: reason.to_owned(),
            });
        }

        let extensions = walker::matching_extensions(library.r#type);
        let preloaded = preload_scan_data(&self.pool, library.id.clone()).await?;
        let estimated_capacity = preloaded.len().max(512);

        let mut report = ScanReport {
            files_found: 0,
            files_inserted: 0,
            files_skipped: 0,
            files_updated: 0,
            files_marked_missing: 0,
            files_reappeared: 0,
            files_relinked: 0,
            issues: Vec::new(),
        };

        // ── Phase 1: walk the filesystem, collect file metadata ─────────────

        let mut scanned_files: Vec<walker::ScannedFile> = Vec::with_capacity(estimated_capacity);
        let mut coverage = walker::Coverage::default();
        coverage.seen.reserve(estimated_capacity);

        let mut files_found = 0u64;
        let progress_library_id = library.id.clone();

        walker::walk_directory(&mut walker::WalkDirectoryParams {
            root: root_path,
            extensions,
            scanned_files: &mut scanned_files,
            coverage: &mut coverage,
            #[cfg(test)]
            fault: self.fault.as_ref(),
            report: &mut report,
            // TV libraries keep the show/season shape: a non-season dir below a show
            // (Featurettes, Deleted Scenes, …) is not descended, so no fake show is scaffolded.
            tv_layout: library.r#type == LibraryType::Tv,
            cancel,
            on_file_found: Some(Box::new(move || {
                files_found += 1;
                if files_found.is_multiple_of(100) {
                    on_progress(ScanWalkProgress {
                        library_id: progress_library_id.clone(),
                        files_found,
                    });
                }
            })),
        })
        .await?;

        if cancel.load(Ordering::Relaxed) {
            return Err(ScanError::Cancelled);
        }

        // A different traversal order may discover a file via a second name
        // for its directory. Keep the indexed spelling even if the file changed.
        let aliases = coverage.indexed_aliases(preloaded.keys());
        let mut unresolved_alias = false;
        if !aliases.is_empty() {
            scanned_files.retain_mut(|file| {
                let Some(paths) = aliases.get(&file.db_path) else {
                    return true;
                };
                if paths.len() != 1
                    || coverage.is_partial()
                    || preloaded.contains_key(&file.db_path)
                {
                    unresolved_alias = true;
                    defer_import(&mut report, file);
                    return false;
                }
                file.db_path.clone_from(paths[0]);
                coverage.seen.insert(file.db_path.to_owned());
                true
            });
        }
        // Protect uncertain rows from every absence-based decision, including
        // freeing TV slots. Keep their fingerprints separate: matching new
        // files must wait until a subsequent walk can confirm a move.
        let mut uncertain_ids = HashSet::new();
        let mut uncertain_sizes = HashSet::new();
        let mut protected = HashSet::new();
        for row in preloaded
            .values()
            .filter(|row| coverage.uncertain(&row.path))
        {
            protected.insert(row.path.as_str());
            if let (Some(dev), Some(ino)) = (row.device_id, row.inode) {
                uncertain_ids.insert((dev, ino, row.size));
            }
            if row.missing_since.is_none() {
                uncertain_sizes.insert((row.size, row.mtime));
            }
        }
        let complete = !coverage.is_partial() && !unresolved_alias && protected.is_empty();
        let absent = |path: &str| !coverage.seen.contains(path) && !protected.contains(path);

        // Deterministic order makes same-scan collisions choose the lower path.
        scanned_files.sort_by(|a, b| a.db_path.cmp(&b.db_path));

        // ── Phase 1.5: TV hierarchy — scaffold shows & seasons from filenames ──

        if cancel.load(Ordering::Relaxed) {
            return Err(ScanError::Cancelled);
        }
        let tv_seasons: HashMap<(String, i64), SeasonId> = if library.r#type == LibraryType::Tv {
            self.scaffold_tv_hierarchy(library.id.clone(), &scanned_files)
                .await?
        } else {
            HashMap::new()
        };
        let parsed_tv: HashMap<String, TvBinding> = if library.r#type == LibraryType::Tv {
            scanned_files
                .iter()
                .map(|sf| (sf.db_path.clone(), tv_binding(&sf.db_path, &tv_seasons)))
                .collect()
        } else {
            HashMap::new()
        };

        // ── Phase 2: batch-process collected files against DB state ──────────

        let now = now_secs()?;
        let wa = self.write_actor.as_ref().ok_or_else(|| {
            ScanError::DatabaseError(
                "write_actor not set — call with_write_actor() before running a scan".into(),
            )
        })?;
        let library_type = library.r#type.as_str();

        let mut occupied: HashMap<(SeasonId, i64), (ItemId, String)> = HashMap::new();
        for pre in preloaded.values() {
            if pre.missing_since.is_none()
                && !absent(&pre.path)
                && let (Some(sid), Some(ep)) = (&pre.season_id, pre.episode_number)
            {
                occupied.insert((sid.clone(), ep), (pre.id.clone(), pre.path.clone()));
            }
        }

        let mut to_update: Vec<ScanItemUpdate> = Vec::new();
        let mut reappeared_ids: Vec<ItemId> = Vec::new();
        let mut collisions: Vec<NewScanCollision> = Vec::new();
        let mut new_files: Vec<&walker::ScannedFile> = Vec::new();

        for sf in &scanned_files {
            let Some(pre) = preloaded.get(&sf.db_path) else {
                new_files.push(sf);
                continue;
            };
            let parsed = parsed_tv.get(&sf.db_path).cloned().unwrap_or((None, None));
            let was_missing = pre.missing_since.is_some();
            let mut binding = (pre.season_id.clone(), pre.episode_number);
            let mut conflict: Option<SlotConflict> = None;

            if was_missing {
                if let (Some(sid), Some(ep)) = (&binding.0, binding.1)
                    && let Some((wid, wpath)) = occupied.get(&(sid.clone(), ep))
                    && wid != &pre.id
                {
                    conflict = Some(SlotConflict {
                        winner_item_id: wid.clone(),
                        winner_path: wpath.clone(),
                        season_id: sid.clone(),
                        episode_number: ep,
                    });
                }
            } else if let (Some(psid), Some(pep)) = (parsed.0.clone(), parsed.1)
                && (binding.0.as_ref() != Some(&psid) || binding.1 != Some(pep))
            {
                if let Some((wid, wpath)) = occupied.get(&(psid.clone(), pep)) {
                    if wid != &pre.id {
                        conflict = Some(SlotConflict {
                            winner_item_id: wid.clone(),
                            winner_path: wpath.clone(),
                            season_id: psid.clone(),
                            episode_number: pep,
                        });
                    } else {
                        binding = (Some(psid), Some(pep));
                    }
                } else {
                    if let (Some(osid), Some(oep)) = (&binding.0, binding.1)
                        && occupied
                            .get(&(osid.clone(), oep))
                            .is_some_and(|(id, _)| id == &pre.id)
                    {
                        occupied.remove(&(osid.clone(), oep));
                    }
                    occupied.insert((psid.clone(), pep), (pre.id.clone(), sf.db_path.clone()));
                    binding = (Some(psid), Some(pep));
                }
            }

            if let Some(conflict) = conflict {
                // Intentional: a missing row returning at its exact path while a
                // present replacement owns the slot stays in Missing and is
                // reported as a collision rather than displacing the replacement.
                add_collision(
                    &mut collisions,
                    &library.id,
                    conflict.winner_item_id,
                    &sf.db_path,
                    &conflict.season_id,
                    conflict.episode_number,
                    now,
                );
                collision_issue(&mut report, &sf.db_path, &conflict.winner_path);
                if pre.size != sf.size || pre.mtime != sf.mtime {
                    to_update.push(ScanItemUpdate {
                        id: pre.id.clone(),
                        size: sf.size,
                        mtime: sf.mtime,
                        device_id: sf.device_id,
                        inode: sf.inode,
                        season_id: binding.0,
                        episode_number: binding.1,
                    });
                } else if !was_missing {
                    report.files_skipped += 1;
                }
                continue;
            }

            if was_missing {
                reappeared_ids.push(pre.id.clone());
                if let (Some(sid), Some(ep)) = (&binding.0, binding.1) {
                    occupied
                        .entry((sid.clone(), ep))
                        .or_insert_with(|| (pre.id.clone(), sf.db_path.clone()));
                }
            }
            let changed_meta = pre.size != sf.size || pre.mtime != sf.mtime;
            let binding_changed = binding.0 != pre.season_id || binding.1 != pre.episode_number;
            let identity_changed =
                was_missing && (pre.device_id != sf.device_id || pre.inode != sf.inode);
            if changed_meta || binding_changed || identity_changed {
                to_update.push(ScanItemUpdate {
                    id: pre.id.clone(),
                    size: sf.size,
                    mtime: sf.mtime,
                    device_id: sf.device_id,
                    inode: sf.inode,
                    season_id: binding.0,
                    episode_number: binding.1,
                });
            } else {
                report.files_skipped += 1;
            }
        }

        // Candidates for relinking: current-library rows no longer seen on disk.
        let current_missing: Vec<RelinkCandidate> = preloaded
            .values()
            .filter(|p| absent(&p.path))
            .map(|p| RelinkCandidate {
                id: p.id.clone(),
                library_id: library.id.clone(),
                path: p.path.clone(),
                size: p.size,
                mtime: p.mtime,
                missing_since: p.missing_since,
                season_id: p.season_id.clone(),
                episode_number: p.episode_number,
                device_id: p.device_id,
                inode: p.inode,
            })
            .collect();

        let cross_missing: Vec<RelinkCandidate> = if new_files
            .iter()
            .any(|sf| sf.device_id.is_some() && sf.inode.is_some())
        {
            mariner_db::models::media_item::find_missing_relink_candidates_for_type(
                &self.pool,
                library_type,
                &library.id,
            )
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?
        } else {
            Vec::new()
        };
        let mut used_relink_ids: HashSet<ItemId> = HashSet::new();
        let mut relink_updates: Vec<RelinkMediaItem> = Vec::new();
        let mut to_insert: Vec<NewMediaItem> = Vec::with_capacity(new_files.len());

        'new_file: for sf in new_files {
            let parsed_binding = parsed_tv.get(&sf.db_path).cloned().unwrap_or((None, None));
            let mut candidate: Option<RelinkCandidate> = None;
            let mut ambiguous = false;

            if let (Some(dev), Some(ino)) = (sf.device_id, sf.inode) {
                if uncertain_ids.contains(&(dev, ino, sf.size)) {
                    defer_import(&mut report, sf);
                    continue;
                }
                let mut cands: Vec<RelinkCandidate> = Vec::new();
                for c in current_missing.iter().chain(cross_missing.iter()) {
                    if used_relink_ids.contains(&c.id)
                        || c.device_id != Some(dev)
                        || c.inode != Some(ino)
                        || c.size != sf.size
                    {
                        continue;
                    }
                    if c.library_id != library.id {
                        match tokio::fs::try_exists(&c.path).await {
                            Ok(false) => {}
                            Ok(true) => continue,
                            Err(error) => {
                                report.issues.push(ScanIssue {
                                    path: c.path.clone(),
                                    message: format!(
                                        "cannot verify relink candidate {}/{}: {error}",
                                        sf.db_path, c.path
                                    ),
                                });
                                defer_import(&mut report, sf);
                                continue 'new_file;
                            }
                        }
                    }
                    cands.push(c.clone());
                }
                if cands.len() == 1 {
                    candidate = cands.pop();
                } else if cands.len() > 1 {
                    ambiguous = true;
                    report.issues.push(ScanIssue {
                        path: sf.db_path.clone(),
                        message: format!(
                            "ambiguous relink: {} matches {} missing rows by filesystem identity",
                            sf.db_path,
                            cands.len()
                        ),
                    });
                }
            }

            if candidate.is_none() && !ambiguous {
                if uncertain_sizes.contains(&(sf.size, sf.mtime)) {
                    defer_import(&mut report, sf);
                    continue;
                }
                let mut cands: Vec<RelinkCandidate> = current_missing
                    .iter()
                    .filter(|c| {
                        !used_relink_ids.contains(&c.id)
                            && c.missing_since.is_none()
                            && c.size == sf.size
                            && c.mtime == sf.mtime
                    })
                    .cloned()
                    .collect();
                if cands.len() == 1 {
                    candidate = cands.pop();
                } else if cands.len() > 1 {
                    report.issues.push(ScanIssue {
                        path: sf.db_path.clone(),
                        message: format!(
                            "ambiguous relink: {} matches {} newly missing rows by size+mtime",
                            sf.db_path,
                            cands.len()
                        ),
                    });
                }
            }

            if let Some(cand) = candidate {
                let same_library = cand.library_id == library.id;
                let mut target_binding = if library.r#type == LibraryType::Tv {
                    parsed_binding.clone()
                } else {
                    (None, None)
                };
                let parsed_full = target_binding.0.is_some() && target_binding.1.is_some();
                if library.r#type == LibraryType::Tv && !parsed_full {
                    if same_library {
                        target_binding = (cand.season_id.clone(), cand.episode_number);
                    } else {
                        target_binding = (None, None);
                    }
                }
                if library.r#type == LibraryType::Tv
                    && !same_library
                    && (target_binding.0.is_none() || target_binding.1.is_none())
                {
                    // Cannot rebind into the target library without a parsed episode.
                } else {
                    let mut chosen = target_binding.clone();
                    let mut relink_collision: Option<SlotConflict> = None;
                    let mut can_relink = true;
                    if let (Some(sid), Some(ep)) = (chosen.0.clone(), chosen.1)
                        && let Some((wid, wpath)) = occupied.get(&(sid.clone(), ep))
                        && wid != &cand.id
                    {
                        if same_library {
                            let old_full = matches!(
                                (&cand.season_id, cand.episode_number),
                                (Some(_), Some(_))
                            );
                            let old_free = if let (Some(osid), Some(oep)) =
                                (&cand.season_id, cand.episode_number)
                            {
                                occupied
                                    .get(&(osid.clone(), oep))
                                    .is_none_or(|(id, _)| id == &cand.id)
                            } else {
                                true
                            };
                            if old_full && old_free {
                                chosen = (cand.season_id.clone(), cand.episode_number);
                                relink_collision = Some(SlotConflict {
                                    winner_item_id: wid.clone(),
                                    winner_path: wpath.clone(),
                                    season_id: sid,
                                    episode_number: ep,
                                });
                            } else {
                                can_relink = false;
                            }
                        } else {
                            can_relink = false;
                        }
                    }
                    if can_relink {
                        if let (Some(sid), Some(ep)) = (&chosen.0, chosen.1) {
                            occupied
                                .entry((sid.clone(), ep))
                                .or_insert_with(|| (cand.id.clone(), sf.db_path.clone()));
                        }
                        relink_updates.push(RelinkMediaItem {
                            id: cand.id.clone(),
                            library_id: library.id.clone(),
                            path: sf.db_path.clone(),
                            size: sf.size,
                            mtime: sf.mtime,
                            device_id: sf.device_id,
                            inode: sf.inode,
                            season_id: chosen.0.clone(),
                            episode_number: chosen.1,
                            updated_at: now,
                        });
                        used_relink_ids.insert(cand.id.clone());
                        report.files_relinked += 1;
                        if let Some(collision) = relink_collision {
                            add_collision(
                                &mut collisions,
                                &library.id,
                                collision.winner_item_id,
                                &sf.db_path,
                                &collision.season_id,
                                collision.episode_number,
                                now,
                            );
                            collision_issue(&mut report, &sf.db_path, &collision.winner_path);
                        }
                        continue;
                    }
                }
            }

            to_insert.push(
                NewMediaItem::builder()
                    .library_id(library.id.clone())
                    .path(sf.db_path.clone())
                    .size(sf.size)
                    .mtime(sf.mtime)
                    .device_id(sf.device_id)
                    .inode(sf.inode)
                    .season_id(parsed_binding.0)
                    .episode_number(parsed_binding.1)
                    .album_id(None)
                    .track_number(None)
                    .created_at(now)
                    .updated_at(now)
                    .build()
                    .map_err(|e| ScanError::DatabaseError(e.to_string()))?,
            );
        }

        // Mark newly missing rows first so their freed present slots can be
        // claimed by relinks, episode-binding updates, or replacements. Relinked
        // newly-missing rows are marked too so the relink UPDATE can require
        // `missing_since IS NOT NULL`, then relink clears it again.
        let mut missing_ids: Vec<ItemId> = preloaded
            .values()
            .filter(|p| absent(&p.path) && p.missing_since.is_none())
            .map(|p| p.id.clone())
            .collect();
        missing_ids.sort_by_key(|id| id.to_string());
        let marked_missing_not_relinked = missing_ids
            .iter()
            .filter(|id| !used_relink_ids.contains(*id))
            .count();

        mariner_db::models::media_item::mark_missing_batch(wa, &missing_ids, now)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        report.files_marked_missing = marked_missing_not_relinked;

        let relinked = mariner_db::models::media_item::relink_items_batch(wa, &relink_updates)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        if relinked != relink_updates.len() as u64 {
            let skipped = relink_updates.len() as u64 - relinked;
            report.issues.push(ScanIssue {
                path: String::new(),
                message: format!(
                    "relink updated {relinked} of {} rows; {skipped} skipped by the missing-row guard",
                    relink_updates.len()
                ),
            });
            report.files_relinked = relinked as usize;
        }

        mariner_db::models::media_item::update_size_mtime_batch(wa, &to_update)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        report.files_updated = to_update.len();

        mariner_db::models::media_item::clear_missing_batch(wa, &reappeared_ids)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        report.files_reappeared = reappeared_ids.len();

        let inserted = mariner_db::models::media_item::insert_batch(wa, &to_insert)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        report.files_inserted = inserted.len();

        let inserted_by_path: HashMap<String, ItemId> = inserted
            .iter()
            .map(|i| (i.path.clone(), i.id.clone()))
            .collect();
        for item in &to_insert {
            let path = item.path();
            if let Some(id) = inserted_by_path.get(path)
                && let (Some(sid), Some(ep)) = (item.season_id(), item.episode_number())
            {
                occupied.insert((sid, ep), (id.clone(), path.to_owned()));
            }
        }

        let failed: Vec<&NewMediaItem> = to_insert
            .iter()
            .filter(|item| !inserted_by_path.contains_key(item.path()))
            .collect();
        report.files_skipped += failed.len();
        for item in failed {
            if let (Some(sid), Some(ep)) = (item.season_id(), item.episode_number()) {
                let winner = match occupied.get(&(sid.clone(), ep)) {
                    Some((id, path)) => Some((id.clone(), path.clone())),
                    None => mariner_db::models::media_item::find_present_item_by_slot(
                        &self.pool, &sid, ep,
                    )
                    .await
                    .map_err(|e| ScanError::DatabaseError(e.to_string()))?,
                };
                if let Some((wid, wpath)) = winner {
                    add_collision(
                        &mut collisions,
                        &library.id,
                        wid,
                        item.path(),
                        &sid,
                        ep,
                        now,
                    );
                    collision_issue(&mut report, item.path(), &wpath);
                }
            }
        }
        // This replaces the entire library's warning list. A partial walk
        // cannot prove that a previous conflict disappeared. New observations
        // still reach the scan report; refresh the list on the next full walk.
        if complete {
            mariner_db::models::media_item::replace_scan_collisions(
                wa,
                library.id.clone(),
                &collisions,
            )
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        }

        // Publish after the fact; subscribers react to the finished scan without
        // the scanner knowing them.
        self.events
            .publish(&LibraryScanned {
                library_id: library.id.clone(),
                report: report.clone(),
            })
            .await;

        Ok(report)
    }
}

fn defer_import(report: &mut ScanReport, file: &walker::ScannedFile) {
    report.files_skipped += 1;
    report.issues.push(ScanIssue {
        path: file.db_path.clone(),
        message: "partial scan: import deferred until the possible original path can be checked"
            .into(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use mariner_db::models::{NewMediaMetadata, media_metadata};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    #[test]
    fn scan_error_display_is_stable() {
        assert_eq!(
            ScanError::InvalidLibraryPath {
                library_name: "Movies".into(),
                path: "/nope".into(),
                reason: "does not exist".into(),
            }
            .to_string(),
            "invalid path for library 'Movies': /nope is does not exist"
        );
        assert_eq!(
            ScanError::DatabaseError("disk full".into()).to_string(),
            "database error: disk full"
        );
        assert_eq!(
            ScanError::FsError("permission denied".into()).to_string(),
            "filesystem error: permission denied"
        );
    }

    async fn create_library(
        handle: &mariner_db::write_actor::WriteActorHandle,
        name: &str,
        r#type: LibraryType,
    ) -> Library {
        test_support::seed_library(handle, name, r#type, "").await
    }

    fn touch(path: &Path) {
        fs::write(path, b"content").expect("write test file");
    }

    /// Write content that produces a specific file size.
    fn touch_with_size(path: &Path, size: usize) {
        let content = vec![b'x'; size];
        fs::write(path, content).expect("write test file of size");
    }

    fn assert_no_issues(report: &ScanReport) {
        assert!(
            report.issues.is_empty(),
            "expected no issues, got: {:?}",
            report.issues
        );
    }

    /// Captures every `LibraryScanned` event it receives.
    #[derive(Clone)]
    struct CapturingSubscriber {
        scanned: Arc<Mutex<Vec<LibraryScanned>>>,
    }

    #[async_trait]
    impl EventSubscriber for CapturingSubscriber {
        fn interested_in(&self, event: &dyn DomainEvent) -> bool {
            event.event_name() == LibraryScanned::EVENT_NAME
        }

        async fn handle(&self, event: &dyn DomainEvent) {
            if let Some(ev) = event.as_any().downcast_ref::<LibraryScanned>() {
                self.scanned.lock().unwrap().push(ev.clone());
            }
        }
    }

    #[tokio::test]
    async fn scan_publishes_library_scanned_event() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("temp dir");
        touch(&dir.path().join("movie.mkv"));

        let scanned: Arc<Mutex<Vec<LibraryScanned>>> = Arc::new(Mutex::new(Vec::new()));
        let mut bus = EventBus::new();
        bus.subscribe(CapturingSubscriber {
            scanned: scanned.clone(),
        });

        let report = ScannerService::with_event_bus(pool.clone(), bus)
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan");

        assert_eq!(report.files_inserted, 1, "one file inserted");

        let scanned = scanned.lock().unwrap();
        assert_eq!(scanned.len(), 1, "exactly one LibraryScanned published");
        assert_eq!(scanned[0].library_id, lib.id);
        assert_eq!(scanned[0].report.files_inserted, 1);
        assert_eq!(scanned[0].report.files_found, 1);
    }

    #[tokio::test]
    async fn only_matching_extensions_are_inserted() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("video.mp4"));
        touch(&dir.path().join("video.mkv"));
        touch(&dir.path().join("song.mp3"));
        touch(&dir.path().join("image.jpg"));
        touch(&dir.path().join("README"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 2, "only .mp4 and .mkv match");
        assert_eq!(report.files_inserted, 2);
        assert_eq!(report.files_skipped, 0);
        assert_eq!(report.files_updated, 0);
        assert_eq!(report.files_marked_missing, 0);
        assert_eq!(report.files_reappeared, 0);
        assert_no_issues(&report);
    }

    #[tokio::test]
    async fn music_library_only_inserts_audio_extensions() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Music", LibraryType::Music).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("track.mp3"));
        touch(&dir.path().join("track.flac"));
        touch(&dir.path().join("video.mp4")); // Should be ignored.
        touch(&dir.path().join("doc.pdf")); // Should be ignored.

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 2);
        assert_eq!(report.files_inserted, 2);
        assert_no_issues(&report);
    }

    #[tokio::test]
    async fn other_library_inserts_nothing() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Other", LibraryType::Other).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("anything.mp4"));
        touch(&dir.path().join("data.bin"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 0);
        assert_eq!(report.files_inserted, 0);
        assert_no_issues(&report);
    }

    #[tokio::test]
    async fn hidden_files_and_directories_are_skipped() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("visible.mkv"));
        touch(&dir.path().join(".hidden.mkv"));
        let hidden_dir = dir.path().join(".subdir");
        fs::create_dir(&hidden_dir).expect("create hidden dir");
        touch(&hidden_dir.join("inside.mkv"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 1, "only the visible file");
        assert_eq!(report.files_inserted, 1);
        assert_no_issues(&report);
    }

    #[tokio::test]
    async fn second_scan_does_not_insert_duplicates() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("movie.mp4"));
        touch(&dir.path().join("movie.mkv"));

        // First scan inserts both.
        let report1 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 2);
        assert_eq!(report1.files_skipped, 0);

        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(report2.files_found, 2, "both still found on disk");
        assert_eq!(report2.files_inserted, 0, "no new inserts");
        assert_eq!(report2.files_skipped, 2, "both unchanged");
        assert_eq!(report2.files_updated, 0, "no updates");
        assert_eq!(report2.files_marked_missing, 0, "no missing files");
        assert_eq!(report2.files_reappeared, 0, "no reappeared files");
        assert_no_issues(&report2);
    }

    #[tokio::test]
    async fn unchanged_file_produces_no_update() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        let report1 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 1);

        let item = mariner_db::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id.clone(),
        )
        .await
        .expect("find item");
        let orig_updated_at = item.updated_at;

        // Sleep so any write would land in a later second.
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;

        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(report2.files_skipped, 1);
        assert_eq!(report2.files_updated, 0);

        let item_after = mariner_db::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id,
        )
        .await
        .expect("find item after");
        assert_eq!(
            item_after.updated_at, orig_updated_at,
            "unchanged file should not have updated_at changed"
        );
        assert_eq!(item_after.size, item.size);
        assert_eq!(item_after.mtime, item.mtime);
    }

    #[tokio::test]
    async fn changed_file_updates_size_mtime_without_touching_metadata() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        let report1 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 1);

        let item = mariner_db::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id.clone(),
        )
        .await
        .expect("find item");

        // A metadata row, as a real provider match would leave.
        let t = test_support::now_secs();
        let meta = test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Example Title".to_owned())
                .year(Some(1999))
                .runtime(Some(136))
                .overview(Some(
                    "A computer hacker learns about the true nature of reality.".to_owned(),
                ))
                .poster_url(Some("http://example.com/example_title.jpg".to_owned()))
                .provider(Some("tmdb".to_owned()))
                .provider_id(None)
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("insert metadata");

        // Simulate a re-encode: different size and mtime.
        touch_with_size(&movie_path, 2048);

        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(
            report2.files_updated, 1,
            "file should be flagged as updated"
        );
        assert_eq!(report2.files_skipped, 0, "no skips");
        assert_eq!(report2.files_inserted, 0, "no inserts");

        // A size/mtime update must not delete or alter the metadata row.
        let meta_after = media_metadata::find_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("find metadata after update");
        assert_eq!(meta_after.id, meta.id, "metadata id unchanged");
        assert_eq!(meta_after.title, "Example Title", "title unchanged");
        assert_eq!(meta_after.year, Some(1999), "year unchanged");
        assert_eq!(
            meta_after.provider.as_deref(),
            Some("tmdb"),
            "provider unchanged"
        );

        let item_after = mariner_db::models::media_item::find_by_id(&pool, item.id)
            .await
            .expect("find item after");
        let new_meta = std::fs::metadata(&movie_path).expect("fs metadata");
        assert_eq!(
            item_after.size,
            new_meta.len() as i64,
            "size should match disk"
        );
        assert!(
            item_after.updated_at >= item.updated_at,
            "updated_at should advance"
        );
    }

    #[tokio::test]
    async fn partial_walk_protects_history_and_moves_but_reconciles_healthy_children() {
        use mariner_db::models::playback_state::{self, CompletionUpdate, UpsertPlaybackState};
        for entry_error in [false, true] {
            let db = test_support::test_db().await;
            let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
            let dir = TempDir::new().unwrap();
            let root = dir.path();
            let bad = root.join("Movies");
            let good = root.join("Movies 2");
            fs::create_dir(&bad).unwrap();
            fs::create_dir(&good).unwrap();
            let original = bad.join("file.mkv");
            let moved = good.join("moved.mkv");
            let removed = good.join("gone.mkv");
            let staying = bad.join("stays.mkv");
            touch_with_size(&original, 11);
            touch_with_size(&removed, 22);
            touch_with_size(&staying, 33);
            let mut scanner =
                ScannerService::new(db.pool.clone()).with_write_actor(db.handle.clone());
            scanner.scan_library(&lib, root).await.unwrap();
            let before = preload_scan_data(&db.pool, lib.id.clone()).await.unwrap();
            let id = before[original.to_str().unwrap()].id.clone();
            let viewer = test_support::seed_user(&db.handle, "viewer", false).await;
            playback_state::upsert(
                &db.pool,
                &db.handle,
                &UpsertPlaybackState {
                    user_id: viewer.id.clone(),
                    media_item_id: id.clone(),
                    position_seconds: 100.0,
                    duration_seconds: 100.0,
                    completion: CompletionUpdate::Set(true),
                    updated_at: test_support::now_secs(),
                },
            )
            .await
            .unwrap();
            let history = test_support::seed_playback_state(
                &db.handle, &db.pool, &viewer.id, &id, 45.0, 100.0,
            )
            .await;
            assert_eq!(history.play_count, 1);
            fs::rename(&original, &moved).unwrap();
            fs::remove_file(&removed).unwrap();
            touch_with_size(&good.join("new.mkv"), 44);
            scanner.fault = Some(if entry_error {
                walker::WalkFault::Entry(bad)
            } else {
                walker::WalkFault::Directory(bad)
            });
            let partial = scanner.scan_library(&lib, root).await.unwrap();
            assert!(
                partial
                    .issues
                    .iter()
                    .any(|issue| issue.message.contains("partial scan"))
            );
            assert_eq!(partial.files_marked_missing, 1);
            assert_eq!(partial.files_relinked, 0);
            assert_eq!(partial.files_inserted, 1);
            let during = preload_scan_data(&db.pool, lib.id.clone()).await.unwrap();
            assert!(during[removed.to_str().unwrap()].missing_since.is_some());
            assert!(!during.contains_key(moved.to_str().unwrap()));
            for path in [&original, &staying] {
                let key = path.to_str().unwrap();
                assert_eq!(during[key].id, before[key].id);
                assert!(during[key].missing_since.is_none());
            }
            scanner.fault = None;
            let recovered = scanner.scan_library(&lib, root).await.unwrap();
            assert_eq!(recovered.files_relinked, 1);
            assert_eq!(recovered.files_inserted, 0);
            let after = preload_scan_data(&db.pool, lib.id.clone()).await.unwrap();
            assert_eq!(after.len(), 4);
            assert_eq!(after[moved.to_str().unwrap()].id, id);
            assert_eq!(
                after[staying.to_str().unwrap()].id,
                before[staying.to_str().unwrap()].id
            );
            assert_eq!(
                playback_state::find_by_user_and_item(&db.pool, viewer.id, id)
                    .await
                    .unwrap(),
                Some(history)
            );
        }
    }

    #[tokio::test]
    async fn partial_walk_defers_weak_match_and_keeps_episode_slot_occupied() {
        let db = test_support::test_db().await;
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().unwrap();
        let season = dir.path().join("Show/Season 01");
        fs::create_dir_all(&season).unwrap();
        let episode = season.join("Show.S01E01.mkv");
        touch(&episode);
        let mut scanner = ScannerService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        scanner.scan_library(&lib, dir.path()).await.unwrap();
        let old = preload_scan_data(&db.pool, lib.id.clone()).await.unwrap();
        let original = &old[episode.to_str().unwrap()];
        let replacement = dir.path().join("Show/Show.S01E01.1080p.mkv");
        touch_with_size(&replacement, 87);
        let copy = dir.path().join("Show/Show.S01E02.mkv");
        fs::copy(&episode, &copy).unwrap();
        fs::File::options()
            .write(true)
            .open(&copy)
            .unwrap()
            .set_modified(fs::metadata(&episode).unwrap().modified().unwrap())
            .unwrap();
        scanner.fault = Some(walker::WalkFault::Directory(season));
        let partial = scanner.scan_library(&lib, dir.path()).await.unwrap();
        assert_eq!(partial.files_inserted, 0);
        assert_eq!(partial.files_marked_missing, 0);
        assert!(
            partial
                .issues
                .iter()
                .any(|issue| issue.message.contains("import deferred"))
        );
        assert!(
            partial
                .issues
                .iter()
                .any(|issue| issue.message.contains("episode collision"))
        );
        let during = preload_scan_data(&db.pool, lib.id.clone()).await.unwrap();
        assert_eq!(during.len(), 1);
        let protected = &during[episode.to_str().unwrap()];
        assert_eq!(protected.id, original.id);
        assert_eq!(protected.season_id, original.season_id);
        assert_eq!(protected.episode_number, Some(1));
        scanner.fault = None;
        let recovered = scanner.scan_library(&lib, dir.path()).await.unwrap();
        assert_eq!(recovered.files_inserted, 1);
        assert_eq!(recovered.files_relinked, 0);
    }

    #[tokio::test]
    async fn failed_root_open_never_marks_existing_files_missing() {
        let db = test_support::test_db().await;
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("example.mkv");
        touch(&path);
        let mut scanner = ScannerService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        scanner.scan_library(&lib, dir.path()).await.unwrap();
        fs::remove_file(&path).unwrap();
        scanner.fault = Some(walker::WalkFault::Directory(dir.path().to_owned()));
        assert!(matches!(
            scanner.scan_library(&lib, dir.path()).await,
            Err(ScanError::FsError(_))
        ));
        scanner.fault = None;
        let empty = scanner.scan_library(&lib, dir.path()).await.unwrap();
        assert_eq!(empty.files_marked_missing, 1);
    }

    #[tokio::test]
    async fn unreadable_directory_does_not_abort_scan() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let good_dir = dir.path().join("good");
        fs::create_dir(&good_dir).expect("create good dir");
        touch(&good_dir.join("movie.mkv"));

        let bad_dir = dir.path().join("bad");
        fs::create_dir(&bad_dir).expect("create bad dir");
        touch(&bad_dir.join("lost.mkv"));
        // Unix-only: clear read permission on the directory.
        let mut perms = fs::metadata(&bad_dir).expect("metadata").permissions();
        perms.set_mode(0o000);
        fs::set_permissions(&bad_dir, perms).expect("set permissions");

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should complete despite unreadable dir");

        assert_eq!(report.files_found, 1, "only found the good file");
        assert_eq!(report.files_inserted, 1);
        assert!(
            !report.issues.is_empty(),
            "expected at least one issue for the unreadable directory"
        );

        // Restore permissions so TempDir can clean up.
        let mut writable = fs::metadata(&bad_dir)
            .expect("metadata for restore")
            .permissions();
        writable.set_mode(0o755);
        fs::set_permissions(&bad_dir, writable).expect("restore permissions");
    }

    #[tokio::test]
    async fn two_libraries_do_not_cross_contaminate() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib_a = create_library(&db.handle, "Movies A", LibraryType::Movie).await;
        let lib_b = create_library(&db.handle, "Movies B", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("shared.mkv"));

        let report_a = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib_a, dir.path())
            .await
            .expect("scan A");
        let report_b = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib_b, dir.path())
            .await
            .expect("scan B");

        assert_eq!(report_a.files_inserted, 1);
        assert_eq!(report_b.files_inserted, 1);

        let items_a = mariner_db::models::media_item::find_by_library_id(&pool, lib_a.id)
            .await
            .expect("items A");
        let items_b = mariner_db::models::media_item::find_by_library_id(&pool, lib_b.id)
            .await
            .expect("items B");

        assert_eq!(items_a.len(), 1);
        assert_eq!(items_b.len(), 1);
        assert_ne!(
            items_a[0].id, items_b[0].id,
            "each library has its own media_item row"
        );
    }

    #[tokio::test]
    async fn removed_file_gets_missing_since_without_deleting_or_touching_metadata() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");

        let item = mariner_db::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id.clone(),
        )
        .await
        .expect("find item");

        // A metadata row to prove a missing file never loses its match.
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Deleted Movie".to_owned())
                .year(Some(2000))
                .runtime(None)
                .overview(None)
                .poster_url(None)
                .provider(Some("tmdb".to_owned()))
                .provider_id(None)
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("insert metadata");

        fs::remove_file(&movie_path).expect("remove file");

        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(report2.files_marked_missing, 1, "one file marked missing");
        assert_eq!(report2.files_inserted, 0, "no inserts");
        assert_eq!(report2.files_skipped, 0, "no skips");

        // The row is only flagged, never deleted.
        let item_after = mariner_db::models::media_item::find_by_id(&pool, item.id.clone())
            .await
            .expect("item should still exist (not deleted)");
        assert!(
            item_after.missing_since.is_some(),
            "missing_since should be set"
        );
        assert_eq!(item_after.path, item.path, "path should be preserved");

        // Verify the metadata row also survived.
        let meta_after = media_metadata::find_by_media_item_id(&pool, item.id)
            .await
            .expect("metadata should still exist");
        assert_eq!(
            meta_after.title, "Deleted Movie",
            "metadata title preserved"
        );
    }

    #[tokio::test]
    async fn reappeared_file_clears_missing_since() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");

        fs::remove_file(&movie_path).expect("remove file");

        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(report2.files_marked_missing, 1);

        // Different content guarantees a changed size and mtime versus the preload.
        fs::write(&movie_path, b"new content, definitely different size")
            .expect("write reappeared file");

        let report3 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("third scan");
        assert_eq!(report3.files_reappeared, 1, "file reappeared");
        assert_eq!(report3.files_updated, 1, "size/mtime changed so updated");

        let item = mariner_db::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id,
        )
        .await
        .expect("find item");
        assert!(
            item.missing_since.is_none(),
            "missing_since should be NULL after reappearance"
        );
    }

    #[tokio::test]
    async fn nonexistent_root_path_returns_error() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;

        let err = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, Path::new("/this/path/does/not/exist"))
            .await
            .expect_err("should fail");

        assert!(
            matches!(&err, ScanError::InvalidLibraryPath { .. }),
            "expected InvalidLibraryPath, got: {err}"
        );
    }

    #[tokio::test]
    async fn root_path_is_file_returns_error() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");
        let file_path = dir.path().join("not_a_dir.mkv");
        touch(&file_path);

        let err = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, &file_path)
            .await
            .expect_err("should fail");

        assert!(
            matches!(&err, ScanError::InvalidLibraryPath { .. }),
            "expected InvalidLibraryPath, got: {err}"
        );
    }

    #[tokio::test]
    async fn unreadable_non_utf8_folder_protects_the_persisted_path_and_ambiguous_alias() {
        use std::os::unix::ffi::OsStrExt;
        let db = test_support::test_db().await;
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().unwrap();
        let native = dir.path().join(std::ffi::OsStr::from_bytes(b"movie-\xff"));
        let alias = dir.path().join("movie-\u{fffd}");
        fs::create_dir(&native).unwrap();
        let movie = native.join("film.mkv");
        touch(&movie);
        let mut scanner = ScannerService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        scanner.scan_library(&lib, dir.path()).await.unwrap();
        let before = preload_scan_data(&db.pool, lib.id.clone()).await.unwrap();
        let key = movie.to_string_lossy();
        scanner.fault = Some(walker::WalkFault::Directory(native));
        fs::create_dir(&alias).unwrap();
        touch_with_size(&alias.join("film.mkv"), 100);
        let report = scanner.scan_library(&lib, dir.path()).await.unwrap();
        assert_eq!(report.files_marked_missing, 0);
        assert_eq!(report.files_updated, 0);
        assert_eq!(report.files_inserted, 0);
        fs::remove_dir_all(alias).unwrap();
        let partial = scanner.scan_library(&lib, dir.path()).await.unwrap();
        assert_eq!(partial.files_marked_missing, 0);
        scanner.fault = None;
        scanner.scan_library(&lib, dir.path()).await.unwrap();
        let after = preload_scan_data(&db.pool, lib.id).await.unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(before[key.as_ref()].id, after[key.as_ref()].id);
    }

    #[tokio::test]
    async fn failed_symlink_open_does_not_hide_a_readable_alias_or_steal_identity() {
        let db = test_support::test_db().await;
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().unwrap();
        let target = TempDir::new().unwrap();
        touch(&target.path().join("movie.mkv"));
        let original = dir.path().join("original");
        symlink(target.path(), &original).unwrap();
        let mut scanner = ScannerService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        scanner.scan_library(&lib, dir.path()).await.unwrap();
        let before = preload_scan_data(&db.pool, lib.id.clone()).await.unwrap();
        // Either traversal order must preserve the indexed spelling.
        let other = dir.path().join("nested");
        fs::create_dir(&other).unwrap();
        symlink(target.path(), other.join("second")).unwrap();
        scanner.fault = Some(walker::WalkFault::Directory(original.clone()));
        let partial = scanner.scan_library(&lib, dir.path()).await.unwrap();
        assert_eq!(partial.files_found, 1);
        assert_eq!(partial.files_marked_missing, 0);
        assert_eq!(partial.files_relinked, 0);
        assert_eq!(partial.files_inserted, 0);
        let after = preload_scan_data(&db.pool, lib.id.clone()).await.unwrap();
        let key = original.join("movie.mkv");
        assert_eq!(
            after[key.to_str().unwrap()].id,
            before[key.to_str().unwrap()].id
        );
        scanner.fault = None;
        fs::remove_file(target.path().join("movie.mkv")).unwrap();
        let removed = scanner.scan_library(&lib, dir.path()).await.unwrap();
        assert_eq!(removed.files_marked_missing, 1);
    }

    #[tokio::test]
    async fn symlink_loop_does_not_infinite_loop() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::create_dir(&a).expect("create dir a");
        fs::create_dir(&b).expect("create dir b");

        touch(&a.join("movie.mkv"));

        // a -> b -> a creates a loop.
        symlink(&b, a.join("link_to_b")).expect("symlink a -> b");
        symlink(&a, b.join("link_to_a")).expect("symlink b -> a");

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should not loop");

        assert_eq!(report.files_found, 1, "only the real file");
        assert_eq!(report.files_inserted, 1);
    }

    /// A symlinked directory must be traversed — the common pattern of symlinking a NAS
    /// mount or secondary drive into a library folder.
    #[tokio::test]
    async fn symlink_to_directory_is_traversed() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let real_dir = TempDir::new().expect("create real dir");
        touch(&real_dir.path().join("movie.mkv"));

        let link_name = dir.path().join("nas_mount");
        symlink(real_dir.path(), &link_name).expect("symlink to real dir");

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(
            report.files_found, 1,
            "file inside symlinked directory should be found"
        );
        assert_eq!(report.files_inserted, 1);
        assert_no_issues(&report);
    }

    #[tokio::test]
    async fn tv_scan_scaffolds_show_and_season() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        let show_dir = dir.path().join("Example Title");
        let season_dir = show_dir.join("s01");
        fs::create_dir_all(&season_dir).expect("create dirs");
        touch(&season_dir.join("E01.mkv"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_inserted, 1);

        let shows = mariner_db::models::tv_show::find_by_library_id(&pool, lib.id.clone())
            .await
            .expect("find shows");
        assert_eq!(shows.len(), 1, "one show created");
        assert_eq!(
            shows[0].title, "Example Title",
            "title stored original-case"
        );

        let seasons = mariner_db::models::tv_season::find_by_show_id(&pool, shows[0].id.clone())
            .await
            .expect("find seasons");
        assert_eq!(seasons.len(), 1, "one season created");
        assert_eq!(seasons[0].season_number, 1);

        let items = mariner_db::models::media_item::find_by_library_id(&pool, lib.id)
            .await
            .expect("find items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].season_id, Some(seasons[0].id.clone()));
    }

    #[tokio::test]
    async fn tv_rescan_with_non_ascii_title_keeps_one_show() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        let show_dir = dir.path().join("Élite");
        fs::create_dir_all(show_dir.join("s01")).expect("create dirs");
        touch(&show_dir.join("s01").join("E01.mkv"));
        touch(&show_dir.join("s01").join("E02.mkv"));

        for _ in 0..2 {
            ScannerService::new(pool.clone())
                .with_write_actor(db.handle.clone())
                .scan_library(&lib, dir.path())
                .await
                .expect("scan should succeed");
        }

        let shows = mariner_db::models::tv_show::find_by_library_id(&pool, lib.id)
            .await
            .expect("find shows");
        assert_eq!(shows.len(), 1, "repeated scan must not duplicate Élite");
        assert_eq!(shows[0].title, "Élite");
    }

    #[tokio::test]
    async fn tv_scan_deduplicates_show_across_seasons() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        let show_dir = dir.path().join("Example Title");
        fs::create_dir_all(show_dir.join("s01")).expect("create s01");
        fs::create_dir_all(show_dir.join("s02")).expect("create s02");
        touch(&show_dir.join("s01").join("E01.mkv"));
        touch(&show_dir.join("s02").join("E01.mkv"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_inserted, 2);

        let shows = mariner_db::models::tv_show::find_by_library_id(&pool, lib.id)
            .await
            .expect("find shows");
        assert_eq!(shows.len(), 1, "only one show row");

        let seasons = mariner_db::models::tv_season::find_by_show_id(&pool, shows[0].id.clone())
            .await
            .expect("find seasons");
        assert_eq!(seasons.len(), 2, "two seasons");
        let nums: Vec<i64> = seasons.iter().map(|s| s.season_number).collect();
        assert!(nums.contains(&1));
        assert!(nums.contains(&2));
    }

    #[tokio::test]
    async fn tv_scan_ignores_extras_subtrees_under_a_show() {
        // Extras subtrees under a show are never descended, so a folder name like
        // "Deleted Scenes" cannot scaffold a fake 39-episode show.
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        let show = dir.path().join("Example Title (2013)");
        fs::create_dir_all(show.join("Season 01")).expect("create season");
        touch(&show.join("Season 01").join("Example Title S01E01.mkv"));
        touch(&show.join("Season 01").join("Example Title S01E02.mkv"));

        // Extras by name and by content, season-named folders inside an extras
        // container included.
        let featurettes = show.join("Featurettes");
        fs::create_dir_all(featurettes.join("Season 1").join("Deleted Scenes"))
            .expect("create deleted scenes");
        touch(
            &featurettes
                .join("Season 1")
                .join("Deleted Scenes")
                .join("S01E02 The Tagger.mkv"),
        );
        fs::create_dir_all(featurettes.join("Season 3")).expect("create season 3 extras");
        touch(&featurettes.join("Season 3").join("Get Your Cop On.mkv"));
        fs::create_dir_all(featurettes.join("Specials")).expect("create specials");
        touch(
            &featurettes
                .join("Specials")
                .join("S00E01 Six Minute Preview.mkv"),
        );
        fs::create_dir_all(show.join("Alternate Cuts")).expect("create alternate cuts");
        touch(&show.join("Alternate Cuts").join("S01E03 Alternate.mkv"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 2, "extras files are not walked");
        assert_eq!(report.files_inserted, 2);
        assert_no_issues(&report);

        let shows = mariner_db::models::tv_show::find_by_library_id(&pool, lib.id.clone())
            .await
            .expect("find shows");
        assert_eq!(
            shows.len(),
            1,
            "no fake 'Deleted Scenes' / 'Featurettes' / 'Specials' shows"
        );
        assert_eq!(shows[0].title, "Example Title");

        let items = mariner_db::models::media_item::find_by_library_id(&pool, lib.id)
            .await
            .expect("find items");
        assert_eq!(items.len(), 2, "only the real episodes are inserted");
    }

    #[tokio::test]
    async fn tv_rescan_marks_previously_scaffolded_extras_items_missing() {
        // Extras items from an older scan are no longer walked, so the rescan's "not seen
        // → missing" pass retires them.
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        let show = dir.path().join("Example Title (2013)");
        fs::create_dir_all(show.join("Season 01")).expect("create season");
        touch(&show.join("Season 01").join("Example Title S01E01.mkv"));

        let extras = [
            show.join("Featurettes/Season 1/Deleted Scenes/S01E02 The Tagger.mkv"),
            show.join("Featurettes/Season 3/Get Your Cop On.mkv"),
            show.join("Featurettes/Specials/S00E01 Six Minute Preview.mkv"),
        ];
        for path in &extras {
            fs::create_dir_all(path.parent().expect("extras dir")).expect("create extras dir");
            touch(path);
        }

        // Season-less rows are enough: the "not seen" pass keys on path.
        let now = crate::util::now_secs().expect("now");
        let legacy: Vec<NewMediaItem> = extras
            .iter()
            .map(|path| {
                NewMediaItem::builder()
                    .library_id(lib.id.clone())
                    .path(path.to_string_lossy().to_string())
                    .size(9)
                    .mtime(now)
                    .season_id(None)
                    .episode_number(None)
                    .album_id(None)
                    .track_number(None)
                    .created_at(now)
                    .updated_at(now)
                    .build()
                    .expect("valid item")
            })
            .collect();
        mariner_db::models::media_item::insert_batch(&db.handle, &legacy)
            .await
            .expect("seed legacy extras rows");

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 1);
        assert_eq!(report.files_marked_missing, 3, "legacy extras rows retire");
        assert_no_issues(&report);

        let items = mariner_db::models::media_item::find_by_library_id(&pool, lib.id)
            .await
            .expect("find items");
        let visible: Vec<_> = items.iter().filter(|i| i.missing_since.is_none()).collect();
        assert_eq!(visible.len(), 1, "only the real episode stays visible");
    }

    #[tokio::test]
    async fn colliding_episode_files_are_reported_with_both_paths_and_persisted() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");
        let season = dir.path().join("Show").join("Season 01");
        fs::create_dir_all(&season).expect("create season dir");

        let winner = season.join("Show.S01E01.1080p.mkv");
        let loser = season.join("Show.S01E01.mkv");
        fs::write(&winner, b"aaa").expect("write winner");
        fs::write(&loser, b"bbbb").expect("write loser");

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan");

        assert_eq!(report.files_inserted, 1);
        let issue = report
            .issues
            .iter()
            .find(|i| i.message.contains("episode collision"))
            .expect("collision issue");
        assert!(
            issue
                .message
                .contains(&winner.to_string_lossy().to_string())
        );
        assert!(issue.message.contains(&loser.to_string_lossy().to_string()));

        let (count, collisions) = mariner_db::models::media_item::scan_collisions(&pool, 10)
            .await
            .expect("collisions");
        assert_eq!(count, 1);
        assert_eq!(collisions.len(), 1);
        assert_eq!(collisions[0].winner_path, winner.to_string_lossy());
        assert_eq!(collisions[0].loser_path, loser.to_string_lossy());
        assert_eq!(collisions[0].show_title.as_deref(), Some("Show"));
        assert_eq!(collisions[0].season_number, Some(1));
        assert_eq!(collisions[0].episode_number, 1);

        // A missing warning is only meaningful after complete coverage.
        fs::remove_file(&loser).expect("remove loser");
        let mut scanner = ScannerService::new(pool.clone()).with_write_actor(db.handle.clone());
        scanner.fault = Some(walker::WalkFault::Directory(season));
        let partial = scanner.scan_library(&lib, dir.path()).await.unwrap();
        assert!(!partial.issues.is_empty());
        let (retained, _) = mariner_db::models::media_item::scan_collisions(&pool, 10)
            .await
            .unwrap();
        assert_eq!(retained, 1);
        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("rescan");
        assert_no_issues(&report2);
        let (count2, _) = mariner_db::models::media_item::scan_collisions(&pool, 10)
            .await
            .expect("collisions after clear");
        assert_eq!(count2, 0);
    }

    #[tokio::test]
    async fn replacement_file_takes_a_freed_slot_while_old_missing_history_stays() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");
        let season = dir.path().join("Show").join("Season 01");
        fs::create_dir_all(&season).expect("create season dir");
        let old_path = season.join("Show.S01E01.mkv");
        fs::write(&old_path, b"old-480p").expect("write old");

        ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        let items = mariner_db::models::media_item::find_by_library_id(&pool, lib.id.clone())
            .await
            .expect("items");
        assert_eq!(items.len(), 1);
        let old_id = items[0].id.clone();

        // Avoid CI filesystems reusing the freed inode for the replacement file:
        // this test is about the freed-slot replacement policy, not inode identity.
        db.handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::MediaItems,
                vec!["device_id", "inode"],
                vec![
                    mariner_db::write_actor::SqlValue::integer(i64::MIN),
                    mariner_db::write_actor::SqlValue::integer(i64::MIN),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(old_id.as_str())],
            )
            .await
            .expect("neutralize old inode");

        fs::remove_file(&old_path).expect("remove old");
        let new_path = season.join("Show.S01E01.1080p.mkv");
        fs::write(&new_path, b"new-1080p-replacement").expect("write replacement");

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("replacement scan");
        assert_eq!(report.files_marked_missing, 1);
        assert_eq!(report.files_inserted, 1);
        assert_eq!(report.files_relinked, 0);
        let (count, _) = mariner_db::models::media_item::scan_collisions(&pool, 10)
            .await
            .expect("collisions");
        assert_eq!(count, 0, "missing + present do not collide");

        let after = mariner_db::models::media_item::find_by_library_id(&pool, lib.id)
            .await
            .expect("items after");
        assert_eq!(after.len(), 2);
        let old = after.iter().find(|i| i.id == old_id).expect("old row kept");
        assert!(old.missing_since.is_some());
        let new = after.iter().find(|i| i.id != old_id).expect("new row");
        assert!(new.missing_since.is_none());
        assert_eq!(new.episode_number, Some(1));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn inode_reuse_with_different_size_does_not_relink() {
        use std::os::unix::fs::MetadataExt;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");
        let old_path = dir.path().join("movie-old.mkv");
        fs::write(&old_path, b"old-short").expect("write old");

        ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        let items = mariner_db::models::media_item::find_by_library_id(&pool, lib.id.clone())
            .await
            .expect("items");
        let old_id = items[0].id.clone();

        fs::remove_file(&old_path).expect("remove old");
        let new_path = dir.path().join("movie-new.mkv");
        fs::write(&new_path, b"new-much-longer-content").expect("write replacement");
        let meta = fs::metadata(&new_path).expect("metadata");
        let dev = i64::try_from(meta.dev()).expect("device fits");
        let ino = i64::try_from(meta.ino()).expect("inode fits");

        // Simulate inode reuse: the old missing row now carries the new
        // file's inode but a different recorded size.
        db.handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::MediaItems,
                vec!["device_id", "inode"],
                vec![
                    mariner_db::write_actor::SqlValue::integer(dev),
                    mariner_db::write_actor::SqlValue::integer(ino),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(old_id.as_str())],
            )
            .await
            .expect("simulate inode reuse");

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("rescan");
        assert_eq!(
            report.files_relinked, 0,
            "size mismatch blocks inode relink"
        );
        assert_eq!(report.files_marked_missing, 1);
        assert_eq!(report.files_inserted, 1);

        let after = mariner_db::models::media_item::find_by_library_id(&pool, lib.id)
            .await
            .expect("items after");
        assert_eq!(after.len(), 2);
        let old = after.iter().find(|i| i.id == old_id).expect("old row");
        assert!(old.missing_since.is_some());
        let new = after.iter().find(|i| i.id != old_id).expect("new row");
        assert_eq!(new.path, new_path.to_string_lossy());
    }

    #[tokio::test]
    async fn renamed_file_relinks_preserves_identity_metadata_and_reparses_tv_episode() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");
        let season = dir.path().join("Show").join("Season 01");
        fs::create_dir_all(&season).expect("create season dir");
        let old_path = season.join("Show.S01E01.mkv");
        fs::write(&old_path, b"episode-content").expect("write episode");

        ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        let items = mariner_db::models::media_item::find_by_library_id(&pool, lib.id.clone())
            .await
            .expect("items");
        assert_eq!(items.len(), 1);
        let old_id = items[0].id.clone();

        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(old_id.clone())
                .title("Pilot".to_owned())
                .year(Some(2020))
                .runtime(None)
                .overview(None)
                .poster_url(None)
                .provider(Some("tmdb".to_owned()))
                .provider_id(None)
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("metadata"),
        )
        .await
        .expect("insert metadata");

        let new_path = season.join("Show.S01E02.mkv");
        fs::rename(&old_path, &new_path).expect("rename");
        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("rename scan");
        assert_eq!(report.files_relinked, 1);
        assert_eq!(report.files_inserted, 0);
        assert_eq!(report.files_marked_missing, 0);

        let after = mariner_db::models::media_item::find_by_library_id(&pool, lib.id)
            .await
            .expect("items after");
        assert_eq!(after.len(), 1, "no orphan/new row");
        assert_eq!(after[0].id, old_id, "item identity preserved");
        assert_eq!(after[0].path, new_path.to_string_lossy());
        assert_eq!(after[0].episode_number, Some(2), "new filename respected");
        assert!(after[0].missing_since.is_none());
        let meta = media_metadata::find_optional_by_media_item_id(&pool, old_id)
            .await
            .expect("metadata query")
            .expect("metadata preserved");
        assert_eq!(meta.title, "Pilot");
    }

    #[tokio::test]
    async fn cancel_mid_walk_returns_promptly_without_db_mutation() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");
        // Enough files that the walk is still in flight when cancel arrives.
        for i in 0..12_000 {
            fs::write(dir.path().join(format!("movie_{i:05}.mkv")), b"x").expect("write file");
        }

        let cancel = Arc::new(AtomicBool::new(false));
        let scanner = ScannerService::new(pool.clone()).with_write_actor(db.handle.clone());
        let lib_for_task = lib.clone();
        let root = dir.path().to_path_buf();
        let cancel_for_task = cancel.clone();
        let task = tokio::spawn(async move {
            scanner
                .scan_library_with_progress_cancellable(
                    &lib_for_task,
                    &root,
                    cancel_for_task.as_ref(),
                    |_| {},
                )
                .await
        });

        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        cancel.store(true, Ordering::Relaxed);
        let result = tokio::time::timeout(std::time::Duration::from_secs(2), task)
            .await
            .expect("scan should cancel promptly")
            .expect("join");
        assert!(matches!(result, Err(ScanError::Cancelled)));

        let preload =
            mariner_db::models::media_item::find_scan_preload_by_library_id(&pool, lib.id)
                .await
                .expect("preload");
        assert!(preload.is_empty(), "cancelled walk must not mutate the DB");
    }
}
