//! Media marker rows. Sources layer non-destructively — embedded (file chapters),
//! detection (cross-episode audio analysis), manual (admin override) — and the
//! player's precedence is manual > detection > embedded.

use crate::{ItemId, MediaMarkerId};

pub use mariner_types::{DetectionMethod, MarkerKind, MarkerSource};

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaMarker {
    pub id: MediaMarkerId,
    pub media_item_id: ItemId,
    pub kind: MarkerKind,
    pub start_seconds: f64,
    pub end_seconds: Option<f64>,
    /// Embedded chapter title (ffprobe `tags.title`); NULL for derived rows.
    pub title: Option<String>,
    pub source: MarkerSource,
    pub confidence: Option<f64>,
    /// For a classified embedded chapter: the `chapter` row it derives from.
    pub derived_from_chapter_id: Option<MediaMarkerId>,
    /// Which detection method produced a `Detection` row; diagnostic only.
    pub detection_method: Option<DetectionMethod>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A marker to insert. Deliberately has no `title`: only embedded `chapter` rows
/// carry one and they are written by a dedicated path, not through this type.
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

    /// A classified chapter (embedded, interpreted as intro/credits with provenance
    /// back to its source chapter row).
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
