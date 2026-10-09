//! Media marker data model — one row per chapter / intro / credits segment.
//!
//! `media_markers` is a platform primitive (D-1): `chapter` rows serve
//!  (chapter jump) and `intro`/`credits` rows serve (skip).
//! Sources layer non-destructively (D-2): embedded (from the file's
//! chapters), detection (cross-episode audio analysis), manual (admin
//! override) — precedence for the player is manual > detection > embedded.

use crate::{ItemId, MediaMarkerId};

pub use mariner_types::{DetectionMethod, MarkerKind, MarkerSource};

/// A persisted media marker row.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaMarker {
    pub id: MediaMarkerId,
    pub media_item_id: ItemId,
    pub kind: MarkerKind,
    pub start_seconds: f64,
    pub end_seconds: Option<f64>,
    /// Embedded chapter title (ffprobe `tags.title`); NULL for derived
    /// (intro/credits) and non-embedded rows.
    pub title: Option<String>,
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
///
/// Deliberately has no `title`: only embedded `chapter` rows carry one, and
/// they are written by the dedicated embedded-marker path, not through this
/// type (detection/manual rows are always title-less).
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
