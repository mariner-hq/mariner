//! Media marker data model — one row per chapter / intro / credits segment.
//!
//! `media_markers` is a platform primitive (D-1): `chapter` rows serve
//! MAR-070 (chapter jump) and `intro`/`credits` rows serve MAR-045 (skip).
//! Sources layer non-destructively (D-2): embedded (from the file's
//! chapters), detection (cross-episode audio analysis), manual (admin
//! override) — precedence for the player is manual > detection > embedded.

use crate::domain::{ItemId, MediaMarkerId};
use serde::Serialize;

/// The kind of segment a marker describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Serialize)]
#[sqlx(rename_all = "lowercase")]
pub enum MarkerKind {
    /// A plain embedded chapter (also serves MAR-070 chapter jump).
    Chapter,
    /// The opening title sequence — skippable.
    Intro,
    /// The closing credits — skippable.
    Credits,
}

/// Where a marker came from. Layered, non-destructive (D-2): replacement is
/// source-scoped; the player prefers manual > detection > embedded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Serialize)]
#[sqlx(rename_all = "lowercase")]
pub enum MarkerSource {
    /// Extracted from the file's embedded chapter markers via ffprobe.
    Embedded,
    /// Derived from cross-episode audio-similarity analysis.
    Detection,
    /// Set by an admin (overrides lower layers without deleting them).
    Manual,
}

/// Which detection method produced a `Detection`-source row (D-17).
/// Diagnostic provenance for the corpus pass — never read by the player, the
/// API DTO, or D-2 precedence; `NULL` on embedded/manual rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Serialize)]
#[sqlx(rename_all = "lowercase")]
pub enum DetectionMethod {
    /// Cross-episode audio consensus (D-6) — the primary detector.
    Audio,
    /// Single-episode structural fallback: a sustained black-frame run near
    /// the file end (D-11/D-13) — credits with episode-specific music.
    Structural,
    /// Both signals fired and were fused (D-11 amendment): union of
    /// contiguous/overlapping intervals, else the longer interval wins.
    Fused,
}

/// A persisted media marker row.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaMarker {
    pub id: MediaMarkerId,
    pub media_item_id: ItemId,
    pub kind: MarkerKind,
    pub start_seconds: f64,
    pub end_seconds: Option<f64>,
    pub source: MarkerSource,
    pub confidence: Option<f64>,
    /// For classified embedded chapters: the `chapter` row this interpretation
    /// derives from (D-3 provenance).
    pub derived_from_chapter_id: Option<MediaMarkerId>,
    /// For `Detection` rows: which method produced it (D-17). Diagnostic only.
    pub detection_method: Option<DetectionMethod>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A marker to insert — the row fields the WriteActor persists.
#[derive(Debug, Clone, PartialEq)]
pub struct NewMarker {
    pub kind: MarkerKind,
    pub start_seconds: f64,
    pub end_seconds: Option<f64>,
    pub source: MarkerSource,
    pub confidence: Option<f64>,
    pub derived_from_chapter_id: Option<MediaMarkerId>,
    pub detection_method: Option<DetectionMethod>,
}

impl NewMarker {
    /// A plain chapter row (embedded, no interpretation, no confidence).
    pub fn chapter(start_seconds: f64, end_seconds: Option<f64>) -> Self {
        NewMarker {
            kind: MarkerKind::Chapter,
            start_seconds,
            end_seconds,
            source: MarkerSource::Embedded,
            confidence: None,
            derived_from_chapter_id: None,
            detection_method: None,
        }
    }

    /// A classified chapter (embedded, interpreted as intro/credits with
    /// provenance back to its source chapter row).
    pub fn classified(
        kind: MarkerKind,
        start_seconds: f64,
        end_seconds: f64,
        derived_from_chapter_id: MediaMarkerId,
    ) -> Self {
        NewMarker {
            kind,
            start_seconds,
            end_seconds: Some(end_seconds),
            source: MarkerSource::Embedded,
            confidence: Some(0.9),
            derived_from_chapter_id: Some(derived_from_chapter_id),
            detection_method: None,
        }
    }
}
