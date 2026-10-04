//! Subtitle track data model.
//!
//! One row per discoverable subtitle track for a media item: embedded
//! streams (probed from the container via ffprobe) and co-located sidecar
//! files srt/.ass/.vtt). Rows are written by the discovery step of
//! `SubtitleService` on the first `GET /items/{id}/subtitles` request —
//! never during scanning or enrichment.

use crate::models::error::ModelError;
use crate::{ItemId, SubtitleId};
use std::str::FromStr;

/// Bridge `SubtitleSource` to/from SQLite TEXT via the existing string
/// representation — same pattern as `LibraryType`.
impl sqlx::Type<sqlx::Sqlite> for SubtitleSource {
    fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
        <String as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for SubtitleSource {
    fn decode(
        value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
        let s = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
        SubtitleSource::from_str(&s).map_err(|e| e.to_string().into())
    }
}

/// Where a subtitle track comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleSource {
    /// A subtitle stream embedded in the media container.
    Embedded,
    /// A co-located sidecar file srt/.ass/.vtt) next to the media file.
    External,
    /// A provider-fetched file cached on disk (not a co-located sidecar).
    Downloaded,
}

impl SubtitleSource {
    /// Return the SQL-compatible string representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            SubtitleSource::Embedded => "embedded",
            SubtitleSource::External => "external",
            SubtitleSource::Downloaded => "downloaded",
        }
    }
}

impl FromStr for SubtitleSource {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "embedded" => Ok(SubtitleSource::Embedded),
            "external" => Ok(SubtitleSource::External),
            "downloaded" => Ok(SubtitleSource::Downloaded),
            other => Err(ModelError::InvalidSubtitleSource(other.to_owned())),
        }
    }
}

/// One discoverable subtitle track for a media item.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Subtitle {
    pub id: SubtitleId,
    pub media_item_id: ItemId,
    /// ISO 639 code (lowercased); `None` when unknown or unrecognized.
    pub language: Option<String>,
    /// Human-readable title (stream tag or provider release name), if any.
    pub title: Option<String>,
    /// Normalized format name (`srt`/`ass`/`vtt`) or the raw codec for
    /// unsupported formats (e.g. `hdmv_pgs_subtitle`).
    pub format: String,
    pub source: SubtitleSource,
    /// `disposition.forced` for embedded tracks; always `false` for sidecars.
    pub forced: bool,
    /// `disposition.default` for embedded tracks; always `false` for sidecars.
    pub is_default: bool,
    /// `disposition.hearing_impaired` (SDH/CC) for embedded tracks.
    pub hearing_impaired: bool,
    /// ffprobe stream index for embedded tracks; `None` for sidecars.
    pub track_index: Option<i64>,
    /// Sidecar path (external) or extracted/converted cache file (embedded,
    /// once materialized — `None` until then; downloaded rows point at the
    /// cached provider file).
    pub file_path: Option<String>,
    /// The WebVTT cache file once converted; `None` until conversion (never
    /// set for native-VTT tracks, whose `file_path` is already servable).
    pub converted_path: Option<String>,
    /// Provider name for downloaded tracks (e.g. "opensubtitles").
    pub provider: Option<String>,
    /// Provider-side file id, used to dedupe downloads.
    pub provider_file_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new subtitle track row.
#[derive(Debug, Clone, PartialEq)]
pub struct NewSubtitle {
    pub media_item_id: ItemId,
    pub language: Option<String>,
    pub title: Option<String>,
    pub format: String,
    pub source: SubtitleSource,
    pub forced: bool,
    pub is_default: bool,
    pub hearing_impaired: bool,
    pub track_index: Option<i64>,
    pub file_path: Option<String>,
    pub converted_path: Option<String>,
    pub provider: Option<String>,
    pub provider_file_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}
