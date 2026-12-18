use super::*;

use serde::Deserialize;
use serde::Serialize;
use utoipa::ToSchema;
/// Simple health-check body response.
///
/// Used by monitoring tools and load balancers to verify the service is
/// running.
#[derive(Debug, Serialize, ToSchema)]
pub struct HealthResponse {
    /// Always "ok" when the server is healthy.
    pub status: String,
}

impl HealthResponse {
    /// Create a healthy response.
    pub fn healthy() -> Self {
        HealthResponse {
            status: "ok".to_owned(),
        }
    }
}

/// One activity-feed entry as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct ActivityFeedEntryDto {
    pub id: String,
    /// The event's stable name (e.g. `library.scanned`).
    pub event_name: String,
    /// The serialized event object, including its `event` field.
    pub event_data: serde_json::Value,
    pub created_at: i64,
}

impl ActivityFeedEntryDto {
    /// Build an entry DTO from a stored feed row.
    pub fn from_entry(e: &mariner_core::ActivityFeedEntry) -> Self {
        ActivityFeedEntryDto {
            id: e.id.to_string(),
            event_name: e.event_name.clone(),
            event_data: serde_json::from_str(&e.event_data).unwrap_or(serde_json::Value::Null),
            created_at: e.created_at,
        }
    }
}

/// Paginated activity feed.
#[derive(Debug, Serialize, ToSchema)]
pub struct ActivityFeedResponse {
    pub items: Vec<ActivityFeedEntryDto>,
    /// Total number of stored entries (for pagination metadata).
    pub total: i64,
}

impl ActivityFeedResponse {
    pub fn from_parts(items: Vec<ActivityFeedEntryDto>, total: i64) -> Self {
        ActivityFeedResponse { items, total }
    }
}

/// One webhook config as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct WebhookConfigResponse {
    pub id: String,
    pub url: String,
    pub event_types: Vec<String>,
    pub created_by: String,
    pub created_at: i64,
    pub enabled: bool,
}

impl WebhookConfigResponse {
    /// Build a config DTO from a stored webhook config row.
    pub fn from_config(c: &mariner_core::WebhookConfig) -> Self {
        WebhookConfigResponse {
            id: c.id.to_string(),
            url: c.url.clone(),
            event_types: c.parsed_event_types(),
            created_by: c.created_by.to_string(),
            created_at: c.created_at,
            enabled: c.enabled,
        }
    }
}

/// All webhook configs.
#[derive(Debug, Serialize, ToSchema)]
pub struct WebhookConfigsResponse {
    pub items: Vec<WebhookConfigResponse>,
}

impl WebhookConfigsResponse {
    /// Build the config-list DTO from the mapped config rows.
    pub fn new(items: Vec<WebhookConfigResponse>) -> Self {
        WebhookConfigsResponse { items }
    }
}

// ── Admin: system info / storage ────────────────────────────────────────────

/// Aggregate counters for the admin overview dashboard.
#[derive(Debug, Serialize, ToSchema)]
pub struct SystemCountsResponse {
    pub libraries: i64,
    pub items: i64,
    pub missing_items: i64,
    pub shows: i64,
    /// Present items in movie-type libraries.
    pub movies: i64,
    pub users: i64,
    pub active_sessions: i64,
    pub active_downloads: i64,
    pub total_media_bytes: i64,
    /// Present MOVIE-library items needing a metadata match — the unified
    /// needs-review union (flagged for review, on a filename fallback, or
    /// never enriched). TV-library standalone files never count here — they
    /// roll up into their parent show.
    pub needs_review_movies: i64,
    /// TV shows needing enrichment — no poster, or any present episode
    /// lacking real metadata (whole-show count; episodes roll up).
    pub needs_review_shows: i64,
}

impl SystemCountsResponse {
    pub fn from_counts(c: &mariner_core::services::SystemCounts) -> Self {
        SystemCountsResponse {
            libraries: c.libraries,
            items: c.items,
            missing_items: c.missing_items,
            shows: c.shows,
            movies: c.movies,
            users: c.users,
            active_sessions: c.active_sessions,
            active_downloads: c.active_downloads,
            total_media_bytes: c.total_media_bytes,
            needs_review_movies: c.needs_review_movies,
            needs_review_shows: c.needs_review_shows,
        }
    }
}

/// Server identity + counters for the admin overview.
#[derive(Debug, Serialize, ToSchema)]
pub struct SystemInfoResponse {
    pub version: String,
    pub server_name: String,
    pub os: String,
    pub arch: String,
    pub hostname: String,
    pub uptime_seconds: u64,
    pub counts: SystemCountsResponse,
    pub oidc: Option<OidcStatusResponse>,
}

impl SystemInfoResponse {
    // DTO-assembly convenience: all eight values come from one `SystemService`
    // snapshot at the single call site; a context struct would add a type
    // for one caller.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        version: String,
        server_name: String,
        os: String,
        arch: String,
        hostname: String,
        uptime_seconds: u64,
        counts: SystemCountsResponse,
        oidc: Option<OidcStatusResponse>,
    ) -> Self {
        SystemInfoResponse {
            version,
            server_name,
            os,
            arch,
            hostname,
            uptime_seconds,
            counts,
            oidc,
        }
    }
}

/// Per-library storage footprint.
#[derive(Debug, Serialize, ToSchema)]
pub struct LibraryStorageResponse {
    pub library_id: String,
    pub name: String,
    pub item_count: i64,
    pub present_bytes: i64,
    pub missing_count: i64,
    /// `movie`/`tv`/`music`/`other` — lets the overview group storage by type.
    pub library_type: String,
}

impl LibraryStorageResponse {
    pub fn from_storage(l: &mariner_core::services::LibraryStorage) -> Self {
        LibraryStorageResponse {
            library_id: l.library_id.to_string(),
            name: l.name.clone(),
            item_count: l.item_count,
            present_bytes: l.present_bytes,
            missing_count: l.missing_count,
            library_type: l.library_type.clone(),
        }
    }
}

/// One cache directory's on-disk size.
#[derive(Debug, Serialize, ToSchema)]
pub struct CacheUsageResponse {
    pub name: String,
    pub path: String,
    pub bytes: u64,
}

impl CacheUsageResponse {
    pub fn new(name: &str, path: &std::path::Path, bytes: u64) -> Self {
        CacheUsageResponse {
            name: name.to_owned(),
            path: path.display().to_string(),
            bytes,
        }
    }
}

/// Disk usage of a mounted filesystem.
#[derive(Debug, Serialize, ToSchema)]
pub struct DiskUsageResponse {
    pub path: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_bytes: u64,
}

impl DiskUsageResponse {
    pub fn from_usage(path: &std::path::Path, d: &mariner_core::system::DiskUsage) -> Self {
        DiskUsageResponse {
            path: path.display().to_string(),
            total_bytes: d.total_bytes,
            free_bytes: d.free_bytes,
            used_bytes: d.used_bytes,
        }
    }
}

/// The admin storage page — everything on disk that Mariner owns.
#[derive(Debug, Serialize, ToSchema)]
pub struct StorageResponse {
    pub libraries: Vec<LibraryStorageResponse>,
    pub caches: Vec<CacheUsageResponse>,
    pub data_dir: Option<DiskUsageResponse>,
    pub total_present_bytes: i64,
    pub total_missing_items: i64,
}

impl StorageResponse {
    pub fn new(
        libraries: Vec<LibraryStorageResponse>,
        caches: Vec<CacheUsageResponse>,
        data_dir: Option<DiskUsageResponse>,
        total_present_bytes: i64,
        total_missing_items: i64,
    ) -> Self {
        StorageResponse {
            libraries,
            caches,
            data_dir,
            total_present_bytes,
            total_missing_items,
        }
    }
}

// ── Admin: sessions ─────────────────────────────────────────────────────────

/// A download row as exposed to admins (any user, expired included).
#[derive(Debug, Serialize, ToSchema)]
pub struct AdminDownloadResponse {
    pub id: String,
    pub item_id: String,
    pub title: String,
    /// Artifact size once prepared (`None` while queued/preparing).
    pub size: Option<i64>,
    pub estimated_bytes: i64,
    pub file_exists: bool,
    pub ready: bool,
    /// `queued` | `waiting` | `preparing` | `ready` | `failed` | `cancelled`.
    pub status: String,
    pub created_at: i64,
    /// `None` means the copy never expires (`downloads.ttl_seconds = 0`).
    pub expires_at: Option<i64>,
    pub user_id: String,
    pub username: String,
    pub device_id: Option<String>,
    pub device_label: Option<String>,
    pub tier_name: String,
    pub container: String,
    pub video_codec: String,
    pub subtitle_track_id: Option<String>,
}

/// Derive the user-facing download state from its artifact + linked job.
fn admin_download_status(d: &mariner_core::DownloadWithUser) -> &'static str {
    mariner_core::services::status_from_parts(
        d.ready_at.is_some(),
        d.job_status,
        d.job_waiting_reason,
    )
    .as_str()
}

impl AdminDownloadResponse {
    /// Build an admin download DTO. `title` is the media item's effective
    /// title; `file_exists` is computed in one stat pass by the handler.
    pub fn from_download(
        d: &mariner_core::DownloadWithUser,
        title: &str,
        file_exists: bool,
    ) -> Self {
        AdminDownloadResponse {
            id: d.id.to_string(),
            item_id: d.media_item_id.to_string(),
            title: title.to_owned(),
            size: d.file_size,
            estimated_bytes: d.estimated_bytes,
            file_exists,
            ready: d.ready_at.is_some(),
            status: admin_download_status(d).to_owned(),
            created_at: d.created_at,
            expires_at: (d.expires_at != i64::MAX).then_some(d.expires_at),
            user_id: d.user_id.to_string(),
            username: d.username.clone(),
            device_id: d.device_id.as_ref().map(ToString::to_string),
            device_label: d.device_label.clone(),
            tier_name: d.tier_name.clone(),
            container: d.container.clone(),
            video_codec: d.video_codec.clone(),
            subtitle_track_id: d.subtitle_track_id.as_ref().map(ToString::to_string),
        }
    }
}

// ── Admin: settings ─────────────────────────────────────────────────────────

/// Recorded validation outcome for the effective provider credential.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CredentialDispositionResponse {
    Valid,
    Unverified,
    Rejected,
}

impl From<mariner_core::services::CredentialDisposition> for CredentialDispositionResponse {
    fn from(value: mariner_core::services::CredentialDisposition) -> Self {
        match value {
            mariner_core::services::CredentialDisposition::Valid => Self::Valid,
            mariner_core::services::CredentialDisposition::Unverified => Self::Unverified,
            mariner_core::services::CredentialDisposition::Rejected => Self::Rejected,
        }
    }
}

/// One editable setting with provenance, as exposed to the settings UI.
#[derive(Debug, Serialize, ToSchema)]
pub struct SettingValueResponse {
    pub key: String,
    /// The effective value. For a `secret` setting this is always `null` —
    /// secrets are write-only and never echoed.
    pub value: serde_json::Value,
    /// "default" | "file" | "env" | "db" — where the value comes from.
    pub source: String,
    /// True = takes effect after a restart.
    pub restart_required: bool,
    pub kind: String,
    pub section: String,
    /// For `secret` settings: whether a non-empty value is currently set (so
    /// the UI can show a "•••• set" affordance without revealing it).
    pub is_set: bool,
    /// For keyed-provider secrets: the recorded validation outcome of the
    /// effective key. Rejected keys stay stored but are omitted from the
    /// provider gateway; unverified keys are active provisionally.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_status: Option<CredentialDispositionResponse>,
}

/// One read-only display value (bind/port, TLS, cache dirs, providers…).
#[derive(Debug, Serialize, ToSchema)]
pub struct ReadOnlySettingResponse {
    pub key: String,
    pub value: serde_json::Value,
}

/// The full settings snapshot.
#[derive(Debug, Serialize, ToSchema)]
pub struct SettingsResponse {
    pub editable: Vec<SettingValueResponse>,
    pub read_only: Vec<ReadOnlySettingResponse>,
    /// True while a hot provider gateway rebuild triggered by a setting change
    /// is still running.
    pub provider_gateway_pending: bool,
    /// Generic admin-facing error when the latest provider gateway rebuild was
    /// rejected and the previous gateway remains active.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_gateway_error: Option<String>,
}

impl SettingValueResponse {
    /// Build an editable-setting DTO from a snapshot entry.
    pub fn from_editable(e: &mariner_core::services::EditableSettingInfo) -> Self {
        let secret = e.kind.is_secret();
        let is_set = !secret || !e.value.as_str().unwrap_or("").is_empty();
        SettingValueResponse {
            key: e.key.to_owned(),
            value: if secret {
                serde_json::Value::Null
            } else {
                e.value.clone()
            },
            source: match e.source {
                mariner_core::config_store::Source::Default => "default",
                mariner_core::config_store::Source::File => "file",
                mariner_core::config_store::Source::Env => "env",
                mariner_core::config_store::Source::Db => "db",
            }
            .to_owned(),
            restart_required: e.restart_required,
            kind: format!("{:?}", e.kind).to_lowercase(),
            section: match e.section {
                mariner_core::config::SettingSection::General => "general",
                mariner_core::config::SettingSection::Database => "database",
                mariner_core::config::SettingSection::SignIn => "signin",
                mariner_core::config::SettingSection::Session => "session",
                mariner_core::config::SettingSection::Logging => "logging",
                mariner_core::config::SettingSection::Downloads => "downloads",
                mariner_core::config::SettingSection::Playback => "playback",
                mariner_core::config::SettingSection::Hardware => "hardware",
                mariner_core::config::SettingSection::Streaming => "streaming",
                mariner_core::config::SettingSection::Enrichment => "enrichment",
                mariner_core::config::SettingSection::Events => "events",
                mariner_core::config::SettingSection::Providers => "providers",
                mariner_core::config::SettingSection::Subtitles => "subtitles",
                mariner_core::config::SettingSection::Queue => "queue",
            }
            .to_owned(),
            is_set,
            credential_status: e.credential_status.map(CredentialDispositionResponse::from),
        }
    }
}

impl ReadOnlySettingResponse {
    /// Build a read-only display-value DTO from a snapshot entry.
    pub fn from_read_only(r: &mariner_core::services::ReadOnlySettingInfo) -> Self {
        ReadOnlySettingResponse {
            key: r.key.to_owned(),
            value: r.value.clone(),
        }
    }
}

impl SettingsResponse {
    /// Build the full settings-snapshot DTO.
    pub fn from_snapshot(s: &mariner_core::services::SettingsSnapshot) -> Self {
        SettingsResponse {
            editable: s
                .editable
                .iter()
                .map(SettingValueResponse::from_editable)
                .collect(),
            read_only: s
                .read_only
                .iter()
                .map(ReadOnlySettingResponse::from_read_only)
                .collect(),
            provider_gateway_pending: s.provider_gateway_pending,
            provider_gateway_error: s.provider_gateway_error.clone(),
        }
    }
}

/// The body for `PUT /api/v1/settings/{key}`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateSettingRequest {
    pub value: serde_json::Value,
}

/// Request body for `POST /api/v1/settings/providers/{provider}/validate`.
/// No `Debug`: carries a plaintext provider credential.
#[derive(Deserialize, ToSchema)]
pub struct ValidateProviderCredentialRequest {
    pub key: String,
}

/// Live credential check outcome. `status` is `"valid"` or `"unverified"`;
/// a rejected credential is a 422 `invalid_credentials` error instead.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProviderCredentialValidationResponse {
    pub status: String,
}

impl ProviderCredentialValidationResponse {
    /// Build the response DTO from the service's tri-state success outcome.
    pub fn from_status(status: mariner_core::services::ProviderCredentialStatus) -> Self {
        Self {
            status: status.as_str().to_owned(),
        }
    }
}

/// Result of a successful set/reset.
#[derive(Debug, Serialize, ToSchema)]
pub struct SettingAppliedResponse {
    pub key: String,
    pub value: serde_json::Value,
    pub source: String,
    pub restart_required: bool,
    pub applied: bool,
}

impl SettingAppliedResponse {
    /// Build from a service result; `applied` is always true on success.
    pub fn from_applied(a: mariner_core::services::SettingApplied) -> Self {
        let secret = mariner_core::config::find_setting_def(&a.key)
            .map(|d| d.kind.is_secret())
            .unwrap_or(false);
        SettingAppliedResponse {
            key: a.key,
            value: if secret {
                serde_json::Value::Null
            } else {
                a.value
            },
            source: match a.source {
                mariner_core::config_store::Source::Default => "default",
                mariner_core::config_store::Source::File => "file",
                mariner_core::config_store::Source::Env => "env",
                mariner_core::config_store::Source::Db => "db",
            }
            .to_owned(),
            restart_required: a.restart_required,
            applied: true,
        }
    }
}

// ── Admin: duplicates ───────────────────────────────────────────────────────

/// One member of a duplicate group.
#[derive(Debug, Serialize, ToSchema)]
pub struct DuplicateItemResponse {
    pub id: String,
    pub title: Option<String>,
    pub path: String,
    pub library_name: String,
    pub size: i64,
}

impl DuplicateItemResponse {
    pub fn from_item(i: &mariner_core::DuplicateItem) -> Self {
        DuplicateItemResponse {
            id: i.id.to_string(),
            title: i.title.clone(),
            path: i.path.clone(),
            library_name: i.library_name.clone(),
            size: i.size,
        }
    }
}

/// A group of probable duplicate files.
#[derive(Debug, Serialize, ToSchema)]
pub struct DuplicateGroupResponse {
    /// Canonical identity of the group (`identity:<provider>:<provider_id>` or
    /// `size:<size>:<duration>`) — the key used to resolve/undo it.
    pub group_key: String,
    /// How the group was detected: `identity` (same provider match) or
    /// `size_duration` (same size + probed duration).
    pub reason: String,
    pub size: i64,
    pub duration_seconds: f64,
    pub item_count: i64,
    pub items: Vec<DuplicateItemResponse>,
}

impl DuplicateGroupResponse {
    /// Build a group DTO from the grouped repo row + its (already capped)
    /// member rows in one place.
    pub fn from_group_and_items(
        group: &mariner_core::DuplicateGroup,
        items: &[mariner_core::DuplicateItem],
    ) -> Self {
        DuplicateGroupResponse {
            group_key: group.group_key.clone(),
            reason: group.reason.clone(),
            size: group.size,
            duration_seconds: group.duration_seconds,
            item_count: group.item_count,
            items: items.iter().map(DuplicateItemResponse::from_item).collect(),
        }
    }
}

/// A resolved duplicate group — the admin's undo list entry.
#[derive(Debug, Serialize, ToSchema)]
pub struct DuplicateResolutionResponse {
    pub group_key: String,
    /// `acknowledge` (kept everything) or `remove` (members deleted).
    pub action: String,
    pub resolved_by: Option<String>,
    pub resolved_at: i64,
}

impl DuplicateResolutionResponse {
    pub fn from_resolution(r: &mariner_core::DuplicateResolution) -> Self {
        DuplicateResolutionResponse {
            group_key: r.group_key.clone(),
            action: r.action.clone(),
            resolved_by: r.resolved_by.clone(),
            resolved_at: r.resolved_at,
        }
    }
}

/// The action an admin takes on a duplicate group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DuplicateResolutionAction {
    /// Keep everything; just stop flagging the group.
    Acknowledge,
    /// Delete the listed members (DB rows only) and stop flagging the group.
    Remove,
}

/// Body for `POST /admin/duplicates/resolve`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ResolveDuplicatesRequest {
    pub group_key: String,
    pub action: DuplicateResolutionAction,
    /// Members to delete when `action` is `remove`; ignored otherwise.
    #[serde(default)]
    pub item_ids: Vec<String>,
}

/// Body for `POST /admin/duplicates/undo`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct UndoDuplicateResolutionRequest {
    pub group_key: String,
}

// ── Admin: health ───────────────────────────────────────────────────────────

/// The machine reason a media item sits in a health bucket. A structured enum
/// (not a free string) so the OpenAPI schema enumerates every value and a new
/// bucket can't ship without its reason type also being registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum HealthReason {
    /// The file disappeared from disk (`missing_since` set).
    Missing,
    /// Enrichment flagged the match for manual review.
    NeedsReview,
    /// The item is stuck with a filename-title fallback (`provider='fallback'`)
    /// awaiting a manual re-match.
    Fallback,
}

/// One item in a health bucket.
#[derive(Debug, Serialize, ToSchema)]
pub struct HealthItemResponse {
    pub id: String,
    pub title: Option<String>,
    pub path: String,
    /// Machine reason. One of `missing` | `needs_review` | `fallback`.
    pub reason: HealthReason,
}

/// A health bucket (missing / needs_review / missing-metadata subgroup).
#[derive(Debug, Serialize, ToSchema)]
pub struct HealthGroupResponse {
    pub count: i64,
    pub items: Vec<HealthItemResponse>,
}

impl HealthGroupResponse {
    /// `count` is the true bucket total — it may exceed `items.len` when
    /// the item list is capped.
    pub fn new(count: i64, items: Vec<HealthItemResponse>) -> Self {
        HealthGroupResponse { count, items }
    }
}

impl HealthItemResponse {
    pub fn from_item(i: &mariner_core::HealthItem, reason: HealthReason) -> Self {
        HealthItemResponse {
            id: i.id.to_string(),
            title: i.title.clone(),
            path: i.path.clone(),
            reason,
        }
    }
}

/// One whole-show row in the unified needs-review TV column. Episodes roll up
/// into the show; standalone extras files are a badge, not a count.
#[derive(Debug, Serialize, ToSchema)]
pub struct NeedsReviewShowResponse {
    pub id: String,
    pub title: String,
    /// Why the show is flagged — e.g. "missing poster · 3 episodes without
    /// metadata". Empty when no specific reason applies.
    pub reason: Option<String>,
    /// Standalone TV files (extras, unparseable) in this show's folder that
    /// still need attention — info badge, NOT part of the review count.
    pub unassigned_extras: i64,
}

/// One page of the unified needs-review list (Issue 6) — the health page's
/// Movies / TV Shows columns. Exactly one of `items` / `shows` is populated
/// per `type`; `orphan_extras` is TV-only.
#[derive(Debug, Serialize, ToSchema)]
pub struct NeedsReviewPageResponse {
    /// `"movie"` or `"tv"`.
    pub r#type: String,
    /// True bucket total across ALL pages.
    pub total: i64,
    /// 1-based page number echoed back.
    pub page: i64,
    /// Rows per page (echoed back).
    pub limit: i64,
    /// Movie-kind rows (each carries its `bucket`).
    pub items: Vec<MetadataHealthItemResponse>,
    /// TV-kind rows.
    pub shows: Vec<NeedsReviewShowResponse>,
    /// TV-kind: standalone files whose folder matched no show. Info only —
    /// not a needs-review count.
    pub orphan_extras: i64,
}

impl NeedsReviewPageResponse {
    /// Build one needs-review page from the service result, keyed by the
    /// column kind (movie → `items`, tv → `shows` + extras).
    pub fn from_page(
        kind: mariner_core::services::NeedsReviewKind,
        page: u64,
        limit: u64,
        p: &mariner_core::services::NeedsReviewPage,
    ) -> Self {
        let (r#type, items, shows, orphan_extras) = match kind {
            mariner_core::services::NeedsReviewKind::Movie => (
                "movie".to_owned(),
                p.items
                    .iter()
                    .map(|i| {
                        MetadataHealthItemResponse::from_item_with_bucket(i, i.reason.as_deref())
                    })
                    .collect(),
                Vec::new(),
                0,
            ),
            mariner_core::services::NeedsReviewKind::Tv => (
                "tv".to_owned(),
                Vec::new(),
                p.shows
                    .iter()
                    .map(|s| NeedsReviewShowResponse {
                        id: s.id.to_string(),
                        title: s.title.clone(),
                        reason: (!s.reason.is_empty()).then(|| s.reason.clone()),
                        unassigned_extras: s.unassigned_extras,
                    })
                    .collect(),
                p.orphan_extras,
            ),
        };
        NeedsReviewPageResponse {
            r#type,
            total: p.total,
            page: page as i64,
            limit: limit as i64,
            items,
            shows,
            orphan_extras,
        }
    }
}

/// Per-library pipeline status for the health page.
#[derive(Debug, Serialize, ToSchema)]
pub struct LibraryPipelineStatusResponse {
    pub library_id: String,
    pub name: String,
    pub scan_status: String,
    pub enrichment_status: String,
    pub enrichment_done: i64,
    pub enrichment_total: i64,
    pub enrichment_failed: i64,
    pub probe_status: String,
    pub probe_done: i64,
    pub probe_total: i64,
    pub probe_failed: i64,
}

impl LibraryPipelineStatusResponse {
    pub fn from_library(l: &mariner_core::Library) -> Self {
        LibraryPipelineStatusResponse {
            library_id: l.id.to_string(),
            name: l.name.clone(),
            scan_status: l.scan_status.as_str().to_owned(),
            enrichment_status: l.enrichment_status.as_str().to_owned(),
            enrichment_done: l.enrichment_done,
            enrichment_total: l.enrichment_total,
            enrichment_failed: l.enrichment_failed,
            probe_status: l.probe_status.as_str().to_owned(),
            probe_done: l.probe_done,
            probe_total: l.probe_total,
            probe_failed: l.probe_failed,
        }
    }
}

/// One present-file episode collision (both paths plus the claimed slot).
#[derive(Debug, Serialize, ToSchema)]
pub struct ScanCollisionResponse {
    pub library_id: String,
    pub winner_item_id: String,
    pub winner_path: String,
    pub loser_path: String,
    pub show_title: Option<String>,
    pub season_number: Option<i64>,
    pub episode_number: i64,
}

/// The health report's episode-COLLISION section.
#[derive(Debug, Serialize, ToSchema)]
pub struct ScanCollisionsResponse {
    pub count: i64,
    /// True when `count` exceeds the returned `items` list.
    pub truncated: bool,
    pub items: Vec<ScanCollisionResponse>,
}

impl ScanCollisionsResponse {
    pub fn from_rows(count: i64, rows: &[mariner_core::ScanCollisionView]) -> Self {
        ScanCollisionsResponse {
            count,
            truncated: count > rows.len() as i64,
            items: rows
                .iter()
                .map(|r| ScanCollisionResponse {
                    library_id: r.library_id.to_string(),
                    winner_item_id: r.winner_item_id.to_string(),
                    winner_path: r.winner_path.clone(),
                    loser_path: r.loser_path.clone(),
                    show_title: r.show_title.clone(),
                    season_number: r.season_number,
                    episode_number: r.episode_number,
                })
                .collect(),
        }
    }
}

/// One matched show's remaining episode-level gaps.
#[derive(Debug, Serialize, ToSchema)]
pub struct EpisodeGapShowResponse {
    pub id: String,
    pub title: String,
    /// Present local episodes (regular seasons) without real metadata.
    pub local_unmatched: i64,
    /// Provider episodes (regular seasons) with no present local file.
    pub provider_only: i64,
    /// Gaps in specials (season 0), shown separately from the regular headline.
    pub special_gaps: i64,
    pub local_paths: Vec<String>,
    pub provider_slots: Vec<String>,
    pub local_paths_truncated: bool,
    pub provider_slots_truncated: bool,
}

/// The health report's experimental episode-GAPS section.
#[derive(Debug, Serialize, ToSchema)]
pub struct EpisodeGapsResponse {
    pub count: i64,
    /// True when `count` exceeds the returned `shows` list.
    pub truncated: bool,
    pub shows: Vec<EpisodeGapShowResponse>,
}

impl EpisodeGapsResponse {
    pub fn from_rows(count: i64, rows: &[mariner_core::services::ShowEpisodeGaps]) -> Self {
        EpisodeGapsResponse {
            count,
            truncated: count > rows.len() as i64,
            shows: rows
                .iter()
                .map(|r| EpisodeGapShowResponse {
                    id: r.id.to_string(),
                    title: r.title.clone(),
                    local_unmatched: r.local_unmatched,
                    provider_only: r.provider_only,
                    special_gaps: r.special_gaps,
                    local_paths: r.local_paths.clone(),
                    provider_slots: r.provider_slots.clone(),
                    local_paths_truncated: r.local_paths_truncated,
                    provider_slots_truncated: r.provider_slots_truncated,
                })
                .collect(),
        }
    }
}

/// The aggregate media health report.
#[derive(Debug, Serialize, ToSchema)]
pub struct HealthReportResponse {
    pub checked_at: i64,
    /// "ok" when every bucket is empty, else "attention".
    pub summary: String,
    pub missing: HealthGroupResponse,
    /// Needs-review items and whole TV shows (episodes roll up into their show).
    pub needs_review: BucketSplitResponse,
    /// Items / shows stuck with a filename-title fallback
    /// (`provider = 'fallback'`) awaiting a manual re-match.
    pub fallback: BucketSplitResponse,
    /// Presentable items and shows with no provider, poster or backdrop.
    pub unmatched: BucketSplitResponse,
    pub missing_metadata: MissingMetadataResponse,
    /// Present-file episode collisions (both paths).
    pub collisions: ScanCollisionsResponse,
    /// Matched shows with remaining episode-level metadata/provider gaps.
    pub episode_gaps: EpisodeGapsResponse,
    pub libraries: Vec<LibraryPipelineStatusResponse>,
}

/// The assembled buckets for one health report snapshot.
pub struct HealthReportBuckets {
    pub missing: HealthGroupResponse,
    pub needs_review: BucketSplitResponse,
    pub fallback: BucketSplitResponse,
    pub unmatched: BucketSplitResponse,
    pub missing_metadata: MissingMetadataResponse,
    pub collisions: ScanCollisionsResponse,
    pub episode_gaps: EpisodeGapsResponse,
    pub libraries: Vec<LibraryPipelineStatusResponse>,
}

impl HealthReportResponse {
    /// Assemble the report; `summary` is "ok" when every bucket is empty.
    pub fn new(checked_at: i64, buckets: HealthReportBuckets) -> Self {
        let all_clear = buckets.missing.count == 0
            && [&buckets.needs_review, &buckets.fallback, &buckets.unmatched]
                .iter()
                .all(|group| group.items.count == 0 && group.shows.count == 0)
            && buckets.missing_metadata.items.count == 0
            && buckets.missing_metadata.shows.count == 0
            && buckets.collisions.count == 0;
        HealthReportResponse {
            checked_at,
            summary: if all_clear { "ok" } else { "attention" }.to_owned(),
            missing: buckets.missing,
            needs_review: buckets.needs_review,
            fallback: buckets.fallback,
            unmatched: buckets.unmatched,
            missing_metadata: buckets.missing_metadata,
            collisions: buckets.collisions,
            episode_gaps: buckets.episode_gaps,
            libraries: buckets.libraries,
        }
    }
}

// ── Admin: manual metadata resolve (health page) ────────────────────────────

/// Body for `POST /admin/metadata/{item_id}/search` — search one named
/// provider for the item's library type.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ProviderSearchRequest {
    /// Provider display name (case-insensitive), e.g. "tmdb".
    pub provider: String,
    /// Free-text query sent to the provider.
    pub query: String,
}

/// Body for `POST /admin/metadata/{item_id}/apply` — persist the provider
/// entry identified by its provider id.
/// Persist a provider entry (fetched by its provider id) for a media item.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ProviderApplyRequest {
    /// Provider display name (case-insensitive), e.g. "tmdb".
    pub provider: String,
    /// Provider-specific identifier returned by the search step.
    pub provider_id: String,
}

/// What a show still needs after a manual metadata apply — the apply
/// endpoint reports this instead of a bare 204, so the admin doesn't have to
/// re-check the health page to see whether the show cleared.
#[derive(Debug, Serialize, ToSchema)]
pub struct ShowMetadataGapsResponse {
    /// The show has no poster.
    pub missing_poster: bool,
    /// Present episodes still without real metadata (missing row / fallback /
    /// needs-review flag).
    pub incomplete_episodes: i64,
    /// Those episodes' paths (capped) — the actionable list.
    pub episodes: Vec<String>,
}

/// The metadata-apply response for a whole show: confirmation plus the
/// remaining gaps.
#[derive(Debug, Serialize, ToSchema)]
pub struct ApplyShowMetadataResponse {
    /// Always true when the body is present (a body means the apply succeeded).
    pub applied: bool,
    /// Remaining gaps after the apply.
    pub remaining: ShowMetadataGapsResponse,
}

impl ApplyShowMetadataResponse {
    /// Map the core repo's per-show gaps into the response body.
    pub fn from_gaps(gaps: mariner_core::ShowMetadataGaps) -> Self {
        ApplyShowMetadataResponse {
            applied: true,
            remaining: ShowMetadataGapsResponse {
                missing_poster: gaps.missing_poster,
                incomplete_episodes: gaps.incomplete_episodes,
                episodes: gaps.incomplete_episode_paths,
            },
        }
    }
}

/// One candidate returned by a provider search (the manual-resolve modal's
/// pick list).
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataCandidateResponse {
    pub provider_id: String,
    pub title: String,
    pub year: Option<i64>,
    /// "movie" | "tv" | "music" | other free text.
    pub media_type: String,
    /// Provider thumbnail for the pick list; `null` when the provider has none.
    pub poster_url: Option<String>,
}

/// The configured match providers (the modal's provider picker).
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataProvidersResponse {
    /// Distinct match-provider display names, sorted.
    pub names: Vec<String>,
    /// The default (first-configured) match provider per media type, keyed by
    /// library type — the modal preselects this so the admin doesn't guess.
    pub defaults: MetadataProviderDefaults,
}

/// The default match provider per resolvable media type.
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataProviderDefaults {
    /// First-configured movie match provider (e.g. "tmdb"), if any.
    pub movie: Option<String>,
    /// First-configured TV match provider (e.g. "tvdb"), if any.
    pub tv: Option<String>,
    /// First-configured music match provider (e.g. "musicbrainz"), if any.
    pub music: Option<String>,
}

impl MetadataProviderDefaults {
    pub fn new(movie: Option<String>, tv: Option<String>, music: Option<String>) -> Self {
        MetadataProviderDefaults { movie, tv, music }
    }
}

impl MetadataProvidersResponse {
    /// Build the provider-picker DTO from the configured provider names and
    /// the per-type defaults.
    pub fn new(names: Vec<String>, defaults: MetadataProviderDefaults) -> Self {
        MetadataProvidersResponse { names, defaults }
    }
}

impl MetadataCandidateResponse {
    pub fn from_result(r: &mariner_core::ProviderSearchResult) -> Self {
        MetadataCandidateResponse {
            provider_id: r.provider_id.clone(),
            title: r.title.clone(),
            year: r.year,
            media_type: r.media_type.to_string(),
            poster_url: r.poster_url.clone(),
        }
    }
}

// ── Admin: backups ──────────────────────────────────────────────────────────

/// One backup row.
#[derive(Debug, Serialize, ToSchema)]
pub struct BackupResponse {
    pub id: String,
    pub file_name: String,
    pub size_bytes: i64,
    pub created_at: i64,
    pub created_by: Option<String>,
}

impl BackupResponse {
    /// Build a backup DTO; `file_name` is the file's basename (server-constructed,
    /// never user input).
    pub fn from_backup(b: &mariner_core::Backup) -> Self {
        let file_name = std::path::Path::new(&b.file_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("backup.db")
            .to_owned();
        BackupResponse {
            id: b.id.to_string(),
            file_name,
            size_bytes: b.size_bytes,
            created_at: b.created_at,
            created_by: b.created_by.as_ref().map(|u| u.to_string()),
        }
    }
}

/// Restore-accepted response — the UI shows the restart banner.
#[derive(Debug, Serialize, ToSchema)]
pub struct RestoreAcceptedResponse {
    pub restart_required: bool,
    pub message: String,
}

impl RestoreAcceptedResponse {
    /// Build the accepted-restore DTO; `message` is fixed UI copy.
    pub fn new(restart_required: bool, message: String) -> Self {
        RestoreAcceptedResponse {
            restart_required,
            message,
        }
    }
}

// ── Admin: watch stats ──────────────────────────────────────────────────────

/// One calendar month of watched seconds.
#[derive(Debug, Serialize, ToSchema)]
pub struct MonthlyStatResponse {
    /// "YYYY-MM".
    pub month: String,
    pub watched_seconds: i64,
}

impl MonthlyStatResponse {
    pub fn from_month(m: &mariner_core::MonthlyWatchStat) -> Self {
        MonthlyStatResponse {
            month: m.month.clone(),
            watched_seconds: m.watched_seconds,
        }
    }
}

/// Result of a webhook test delivery.
#[derive(Debug, Serialize, ToSchema)]
pub struct WebhookTestResponse {
    pub delivered: bool,
    /// Why delivery failed (upstream HTTP status or transport error) —
    /// surfaced to the admin so the Test button diagnoses. `null` on success.
    pub reason: Option<String>,
}

impl WebhookTestResponse {
    /// Build the test-delivery DTO from the service result.
    pub fn from_result(r: &mariner_core::services::webhook::WebhookTestResult) -> Self {
        WebhookTestResponse {
            delivered: r.delivered,
            reason: r.reason.clone(),
        }
    }
}

// ── Scan schedules ──────────────────────────────────────────────────────────

/// A per-library scan schedule.
#[derive(Debug, Serialize, ToSchema)]
pub struct ScanScheduleResponse {
    pub id: String,
    pub library_id: String,
    pub enabled: bool,
    pub interval_minutes: i64,
    pub next_run_at: Option<i64>,
    pub last_run_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl ScanScheduleResponse {
    /// Build from a domain schedule row.
    pub fn from_schedule(s: &mariner_core::ScanSchedule) -> Self {
        ScanScheduleResponse {
            id: s.id.to_string(),
            library_id: s.library_id.to_string(),
            enabled: s.enabled,
            interval_minutes: s.interval_minutes,
            next_run_at: s.next_run_at,
            last_run_at: s.last_run_at,
            created_at: s.created_at,
            updated_at: s.updated_at,
        }
    }
}

// ── HLS ─────────────────────────────────────────────────────────────────────

// ── Scheduled tasks ───────────────────────────────────────────────

/// A typed recurrence, mirrored for the API so the generated client is typed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScheduleSpecDto {
    Interval { seconds: u64 },
    Daily { hour: u8, minute: u8 },
    Weekly { weekday: u8, hour: u8, minute: u8 },
}

impl From<&mariner_core::ScheduleSpec> for ScheduleSpecDto {
    fn from(spec: &mariner_core::ScheduleSpec) -> Self {
        match spec {
            mariner_core::ScheduleSpec::Interval { seconds } => {
                ScheduleSpecDto::Interval { seconds: *seconds }
            }
            mariner_core::ScheduleSpec::Daily { hour, minute } => ScheduleSpecDto::Daily {
                hour: *hour,
                minute: *minute,
            },
            mariner_core::ScheduleSpec::Weekly {
                weekday,
                hour,
                minute,
            } => ScheduleSpecDto::Weekly {
                weekday: *weekday,
                hour: *hour,
                minute: *minute,
            },
        }
    }
}

impl From<ScheduleSpecDto> for mariner_core::ScheduleSpec {
    fn from(spec: ScheduleSpecDto) -> Self {
        match spec {
            ScheduleSpecDto::Interval { seconds } => {
                mariner_core::ScheduleSpec::Interval { seconds }
            }
            ScheduleSpecDto::Daily { hour, minute } => {
                mariner_core::ScheduleSpec::Daily { hour, minute }
            }
            ScheduleSpecDto::Weekly {
                weekday,
                hour,
                minute,
            } => mariner_core::ScheduleSpec::Weekly {
                weekday,
                hour,
                minute,
            },
        }
    }
}

/// One scheduled task.
#[derive(Debug, Serialize, ToSchema)]
pub struct ScheduledTaskResponse {
    pub id: String,
    pub kind: String,
    pub subject: Option<String>,
    pub schedule: ScheduleSpecDto,
    pub enabled: bool,
    pub next_run_at: Option<i64>,
    pub last_run_at: Option<i64>,
    pub last_status: Option<String>,
    pub last_error: Option<String>,
    pub last_duration_ms: Option<i64>,
    pub consecutive_failures: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl ScheduledTaskResponse {
    pub fn from_task(task: &mariner_core::ScheduledTask) -> Self {
        let schedule = serde_json::from_str::<mariner_core::ScheduleSpec>(&task.schedule)
            .map(|spec| ScheduleSpecDto::from(&spec))
            .unwrap_or(ScheduleSpecDto::Interval { seconds: 0 });
        ScheduledTaskResponse {
            id: task.id.to_string(),
            kind: task.kind.clone(),
            subject: task.subject.clone(),
            schedule,
            enabled: task.enabled,
            next_run_at: task.next_run_at,
            last_run_at: task.last_run_at,
            last_status: task.last_status.clone(),
            last_error: task.last_error.clone(),
            last_duration_ms: task.last_duration_ms,
            consecutive_failures: task.consecutive_failures,
            created_at: task.created_at,
            updated_at: task.updated_at,
        }
    }
}

/// One execution of a scheduled task.
#[derive(Debug, Serialize, ToSchema)]
pub struct ScheduledTaskRunResponse {
    pub id: String,
    pub task_id: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub status: String,
    pub summary: Option<String>,
    pub error: Option<String>,
}

impl ScheduledTaskRunResponse {
    pub fn from_run(run: &mariner_core::TaskRun) -> Self {
        ScheduledTaskRunResponse {
            id: run.id.to_string(),
            task_id: run.task_id.to_string(),
            started_at: run.started_at,
            finished_at: run.finished_at,
            status: run.status.clone(),
            summary: run.summary.clone(),
            error: run.error.clone(),
        }
    }
}

/// A registered task kind (the admin UI's dropdown).
#[derive(Debug, Serialize, ToSchema)]
pub struct JobKindResponse {
    pub kind: String,
    pub label: String,
    pub requires_subject: bool,
    pub default_spec: Option<ScheduleSpecDto>,
    /// Whether the kind can be enqueued as a one-off queue job.
    pub queueable: bool,
    /// Per-kind in-flight limit when queueable.
    pub concurrency: Option<usize>,
    /// Per-kind dispatch priority when queueable.
    pub priority: Option<i64>,
}

impl JobKindResponse {
    pub fn from_info(info: &mariner_core::services::JobKindInfo) -> Self {
        JobKindResponse {
            kind: info.kind.to_owned(),
            label: info.label.to_owned(),
            requires_subject: info.requires_subject,
            default_spec: info.default_spec.as_ref().map(ScheduleSpecDto::from),
            queueable: info.queueable,
            concurrency: info.concurrency,
            priority: info.priority,
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateScheduledTaskRequest {
    pub kind: String,
    #[serde(default)]
    pub subject: Option<String>,
    pub schedule: ScheduleSpecDto,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateScheduledTaskRequest {
    pub schedule: ScheduleSpecDto,
    pub enabled: bool,
}

/// One library's mount circuit-breaker state, for the admin diagnostics page.
///
/// `last_probe_at` / `next_probe_at` are Unix milliseconds; `None` means the
/// library has never been probed (or no retry is scheduled).
#[derive(Debug, Serialize, ToSchema)]
pub struct LibraryMountResponse {
    /// The library this state belongs to.
    pub library_id: String,
    /// `healthy`, `degraded`, or `offline`.
    pub state: String,
    /// The cached probe failure (or slow-probe note) while not healthy.
    pub last_error: Option<String>,
    /// Unix ms of the last completed probe.
    pub last_probe_at: Option<i64>,
    /// Unix ms of the next scheduled retry.
    pub next_probe_at: Option<i64>,
    /// Consecutive failed probes (drives the backoff).
    pub consecutive_failures: u32,
}

impl LibraryMountResponse {
    /// Project one registry snapshot into the wire shape.
    pub fn from_snapshot(snapshot: &mariner_core::services::MountSnapshot) -> Self {
        Self {
            library_id: snapshot.library_id.to_string(),
            state: snapshot.status.state.as_str().to_owned(),
            last_error: snapshot.status.last_error.clone(),
            last_probe_at: snapshot.status.last_probe_at,
            next_probe_at: snapshot.status.next_probe_at,
            consecutive_failures: snapshot.status.consecutive_failures,
        }
    }
}

/// Mount-health registry snapshot for the admin dashboard.
#[derive(Debug, Serialize, ToSchema)]
pub struct LibraryMountsResponse {
    /// False when the registry is not wired into this server instance.
    pub enabled: bool,
    /// One entry per probed library, sorted by id.
    pub mounts: Vec<LibraryMountResponse>,
}

impl LibraryMountsResponse {
    /// Build the response from a registry snapshot.
    pub fn new(enabled: bool, snapshots: &[mariner_core::services::MountSnapshot]) -> Self {
        Self {
            enabled,
            mounts: snapshots
                .iter()
                .map(LibraryMountResponse::from_snapshot)
                .collect(),
        }
    }
}

// ── Admin: scheduled metadata refresh status ────────────────────────────────

/// One provider's refresh cadence and current state totals.
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataRefreshProviderStatusResponse {
    pub provider: String,
    pub max_age_days: u32,
    pub tracked: i64,
    pub failed: i64,
    pub oldest_refreshed_at: Option<i64>,
    pub newest_refreshed_at: Option<i64>,
}

/// One refresh-state row as exposed to admins: last success/attempt, retry
/// budget, and the last error.
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataRefreshStateResponse {
    pub entity_type: String,
    pub entity_id: String,
    pub provider: String,
    pub provider_key: String,
    pub last_success_at: Option<i64>,
    pub last_attempt_at: Option<i64>,
    pub attempt_count: i64,
    pub last_error: Option<String>,
    pub next_attempt_at: Option<i64>,
    pub updated_at: i64,
}

/// Scheduled metadata/artwork refresh status summary.
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataRefreshStatusResponse {
    pub enabled: bool,
    #[schema(required)]
    pub providers: Vec<MetadataRefreshProviderStatusResponse>,
    #[schema(required)]
    pub recent: Vec<MetadataRefreshStateResponse>,
}

impl MetadataRefreshStatusResponse {
    pub fn from_status(status: &mariner_core::services::MetadataRefreshStatus) -> Self {
        Self {
            enabled: status.enabled,
            providers: status
                .providers
                .iter()
                .map(|provider| MetadataRefreshProviderStatusResponse {
                    provider: provider.provider.clone(),
                    max_age_days: provider.max_age_days,
                    tracked: provider.tracked,
                    failed: provider.failed,
                    oldest_refreshed_at: provider.oldest_refreshed_at,
                    newest_refreshed_at: provider.newest_refreshed_at,
                })
                .collect(),
            recent: status
                .recent
                .iter()
                .map(|state| MetadataRefreshStateResponse {
                    entity_type: state.entity_type.as_str().to_owned(),
                    entity_id: state.entity_id.clone(),
                    provider: state.provider.clone(),
                    provider_key: state.provider_key.clone(),
                    last_success_at: state.last_success_at,
                    last_attempt_at: state.last_attempt_at,
                    attempt_count: state.attempt_count,
                    last_error: state.last_error.clone(),
                    next_attempt_at: state.next_attempt_at,
                    updated_at: state.updated_at,
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_buckets() -> HealthReportBuckets {
        HealthReportBuckets {
            missing: HealthGroupResponse::new(0, vec![]),
            needs_review: BucketSplitResponse::new(
                MetadataHealthGroupResponse::new(0, vec![]),
                MetadataHealthGroupResponse::new(0, vec![]),
            ),
            fallback: BucketSplitResponse::new(
                MetadataHealthGroupResponse::new(0, vec![]),
                MetadataHealthGroupResponse::new(0, vec![]),
            ),
            unmatched: BucketSplitResponse::new(
                MetadataHealthGroupResponse::new(0, vec![]),
                MetadataHealthGroupResponse::new(0, vec![]),
            ),
            missing_metadata: MissingMetadataResponse::new(
                MetadataHealthGroupResponse::new(0, vec![]),
                MetadataHealthGroupResponse::new(0, vec![]),
            ),
            collisions: ScanCollisionsResponse {
                count: 0,
                truncated: false,
                items: vec![],
            },
            episode_gaps: EpisodeGapsResponse {
                count: 0,
                truncated: false,
                shows: vec![],
            },
            libraries: vec![],
        }
    }

    #[test]
    fn health_summary_ignores_provider_only_gaps_but_flags_collisions() {
        let mut buckets = empty_buckets();
        buckets.episode_gaps.count = 3;
        let report = HealthReportResponse::new(1, buckets);
        assert_eq!(
            report.summary, "ok",
            "provider-only episode gaps are informational, not local health failures"
        );

        let mut buckets = empty_buckets();
        buckets.collisions.count = 1;
        let report = HealthReportResponse::new(1, buckets);
        assert_eq!(report.summary, "attention");
    }
}
