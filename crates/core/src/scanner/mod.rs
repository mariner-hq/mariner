//! Filesystem scanner engine — walks library root paths and populates `media_items`.
//!
//! Only [`ScannerService`] and its result/error types are public; the walk is
//! private. All filesystem I/O is async `tokio::fs`, so it is safe to call from
//! HTTP request handlers.

mod orchestrator;
mod service;
mod walker;

pub use orchestrator::{ConfigImportReport, ScanOrchestratorError, ScanOrchestratorService};
pub use service::{ScanError, ScanIssue, ScanReport, ScannerService};

// The extension rules belong to the walker; other crate-internal consumers
// reuse them instead of duplicating the lists.
pub(crate) use walker::matching_extensions;
