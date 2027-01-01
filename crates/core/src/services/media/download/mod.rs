//! Offline downloads: either the source file served immediately, or a queued
//! transcode at a chosen rendition served once ready.
//!
//! This module owns the artifact, rendition and admission policy; execution
//! state lives on the job (`job.rs` is the `download_transcode` handler).

mod admission;
mod cleanup;
mod encoder;
mod job;
mod listing;
mod notifications;
mod rendition;
mod retention;
mod service;
pub mod transfer;
mod types;

#[cfg(test)]
mod tests;

pub use encoder::DownloadEncoders;
pub use rendition::{DownloadCodec, DownloadRendition};
/// The download temp-file shape (`{id}.part.{ext}`), shared with the startup
/// reconciliation sweep so both agree on what this service owns.
pub(crate) use retention::is_partial_name;

pub use service::DownloadService;
pub use types::*;
