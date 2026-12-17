//! Bulk/async enrichment DTOs: the job request, the accepted response, the
//! unified pending page, and the apply preview.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use mariner_core::services::{
    EnrichmentJobConfig, EnrichmentJobFilter, EnrichmentJobTarget, EnrichmentMode,
    EnrichmentPreviewRow, EnrichmentTargetKind, PendingEnrichmentPage, PendingMetadataRow,
};

/// `auto` re-runs matching; `apply` writes an explicit provider choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EnrichmentModeDto {
    Auto,
    Apply,
}

impl From<EnrichmentModeDto> for EnrichmentMode {
    fn from(value: EnrichmentModeDto) -> Self {
        match value {
            EnrichmentModeDto::Auto => Self::Auto,
            EnrichmentModeDto::Apply => Self::Apply,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EnrichmentTargetKindDto {
    Item,
    Show,
}

impl From<EnrichmentTargetKindDto> for EnrichmentTargetKind {
    fn from(value: EnrichmentTargetKindDto) -> Self {
        match value {
            EnrichmentTargetKindDto::Item => Self::Item,
            EnrichmentTargetKindDto::Show => Self::Show,
        }
    }
}

impl From<EnrichmentTargetKind> for EnrichmentTargetKindDto {
    fn from(value: EnrichmentTargetKind) -> Self {
        match value {
            EnrichmentTargetKind::Item => Self::Item,
            EnrichmentTargetKind::Show => Self::Show,
        }
    }
}

/// One explicit enrichment target. `provider` and `provider_id` are required
/// together in `apply` mode and forbidden in `auto`.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct EnrichmentTargetRequest {
    pub kind: EnrichmentTargetKindDto,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
}

impl From<&EnrichmentTargetRequest> for EnrichmentJobTarget {
    fn from(value: &EnrichmentTargetRequest) -> Self {
        Self {
            kind: value.kind.into(),
            id: value.id.clone(),
            provider: value.provider.clone(),
            provider_id: value.provider_id.clone(),
        }
    }
}

/// Server-side pending filter, resolved when the job starts.
#[derive(Debug, Clone, Default, Deserialize, Serialize, ToSchema)]
pub struct EnrichmentFilterRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_id: Option<String>,
    /// `"movie"` or `"tv"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// `"missing"`, `"needs_review"`, `"fallback"` or `"unmatched"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<String>,
}

impl From<&EnrichmentFilterRequest> for EnrichmentJobFilter {
    fn from(value: &EnrichmentFilterRequest) -> Self {
        Self {
            library_id: value.library_id.clone(),
            kind: value.kind.clone(),
            bucket: value.bucket.clone(),
        }
    }
}

/// Enqueue one bulk/async enrichment job.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct BulkEnrichmentRequest {
    pub mode: EnrichmentModeDto,
    #[serde(default)]
    pub targets: Vec<EnrichmentTargetRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<EnrichmentFilterRequest>,
    #[serde(default)]
    pub dry_run: bool,
}

impl From<BulkEnrichmentRequest> for EnrichmentJobConfig {
    fn from(value: BulkEnrichmentRequest) -> Self {
        Self {
            mode: value.mode.into(),
            targets: value.targets.iter().map(Into::into).collect(),
            filter: value.filter.as_ref().map(Into::into),
            dry_run: value.dry_run,
        }
    }
}

/// The job id accepted for asynchronous processing.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct EnrichmentAcceptedResponse {
    pub job_id: String,
}

/// Synchronous dry-run request for `apply` targets.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct EnrichmentPreviewRequest {
    pub targets: Vec<EnrichmentTargetRequest>,
}

/// One resolved preview row. `error` is per target, so one bad id does not hide
/// the rest of the batch.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct EnrichmentPreviewRowResponse {
    pub kind: EnrichmentTargetKindDto,
    pub id: String,
    pub provider: String,
    pub provider_id: String,
    pub title: Option<String>,
    pub year: Option<i64>,
    pub media_type: Option<String>,
    pub poster_url: Option<String>,
    pub error: Option<String>,
}

impl EnrichmentPreviewRowResponse {
    pub fn from_row(value: EnrichmentPreviewRow) -> Self {
        Self {
            kind: value.kind.into(),
            id: value.id,
            provider: value.provider,
            provider_id: value.provider_id,
            title: value.title,
            year: value.year,
            media_type: value.media_type,
            poster_url: value.poster_url,
            error: value.error,
        }
    }
}

/// One pending metadata row (movie item or TV show).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PendingEnrichmentRowResponse {
    pub id: String,
    /// `"item"` or `"show"`.
    pub kind: String,
    pub title: String,
    pub path: Option<String>,
    pub library_id: String,
    pub library_name: String,
    /// `"movie"` or `"tv"`.
    pub media_type: String,
    /// `"missing"` | `"needs_review"` | `"fallback"` | `"unmatched"`.
    pub bucket: String,
    /// Human-readable detail — e.g. "missing poster" for a matched movie with
    /// no artwork, or a show's poster/episode gaps; `null` when none applies.
    pub reason: Option<String>,
}

impl PendingEnrichmentRowResponse {
    pub fn from_row(value: &PendingMetadataRow) -> Self {
        Self {
            id: value.id.clone(),
            kind: value.kind.clone(),
            title: value.title.clone(),
            path: value.path.clone(),
            library_id: value.library_id.to_string(),
            library_name: value.library_name.clone(),
            media_type: value.media_type.clone(),
            bucket: value.bucket.clone(),
            reason: value.reason(),
        }
    }
}

/// One page of the unified pending list.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PendingEnrichmentPageResponse {
    pub total: i64,
    pub page: u64,
    pub limit: u64,
    pub rows: Vec<PendingEnrichmentRowResponse>,
}

impl PendingEnrichmentPageResponse {
    pub fn from_page(value: &PendingEnrichmentPage) -> Self {
        Self {
            total: value.total,
            page: value.page,
            limit: value.limit,
            rows: value
                .rows
                .iter()
                .map(PendingEnrichmentRowResponse::from_row)
                .collect(),
        }
    }
}
