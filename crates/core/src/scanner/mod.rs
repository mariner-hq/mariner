//! Filesystem scanner engine — walks library root paths and populates `media_items`.
//!
//! First scan inserts new files; subsequent rescans add change detection,
//! missing-file marking, and reappearance detection on top of that.
//!
//! # Public API
//!
//! External modules import only [`ScannerService`] (plus the result/error
//! types it returns). The filesystem-walk implementation lives in the
//! private `walker` module and is not part of this crate's public API.
//!
//! # Async safety
//!
//! All filesystem I/O in the scanner uses `tokio::fs` (async) throughout —
//! `tokio::fs::read_dir`, `tokio::fs::symlink_metadata`, `tokio::fs::canonicalize`.
//! The scanner is safe to call from HTTP request handlers (trigger-scan,
//! scheduled rescan).
//!
//! The `mariner-bench` binary also calls the scanner from a `tokio::main`
//! context; the async I/O there is purely sequential (single bench thread) and
//! does not contend with other tasks.

mod orchestrator;
mod service;
mod walker;

pub use orchestrator::{ConfigImportReport, ScanOrchestratorError, ScanOrchestratorService};
pub use service::{ScanError, ScanIssue, ScanReport, ScannerService};

// The extension rules belong to the walker; the folder-probe and other
// crate-internal consumers reuse them instead of duplicating the lists.
pub(crate) use walker::matching_extensions;
