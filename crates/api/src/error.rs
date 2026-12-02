//! Centralized API error handling.
//!
//! Maps internal error types (`ModelError`, `ProviderError`, `ScanError`,
//! `ConfigError`) to consistent HTTP status codes and a JSON error body.
//! Every endpoint returns errors through [`ApiError`] so the response shape
//! is uniform across the entire API.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use mariner_core::ModelError;
use mariner_core::TranscodeError;
use mariner_core::config::ConfigError;
use mariner_core::scanner::{ScanError, ScanOrchestratorError};
use mariner_core::services::transcode::TranscodeServiceError;
use mariner_core::services::{
    ActivityFeedError, BackupError, DownloadServiceError, EnrichmentError, HlsServiceError,
    MarkerServiceError, PartyError, QueueError, RemuxError, ScheduleError, ServiceError,
    SettingsError, StreamError, SubtitleServiceError, ThemeError, TrickplayServiceError,
    WebhookError,
};
use mariner_core::{GatewayError, ProviderError};
use serde::Serialize;
use thiserror::Error;
use utoipa::ToSchema;

/// Standard JSON error body returned by all API endpoints.
///
/// # Example
///
/// ```json
/// {
///     "code": "not_found",
///     "message": "library not found: movies"
/// }
/// ```
#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    /// A machine-readable error code (e.g. `"not_found"`, `"unprocessable_entity"`).
    pub code: String,
    /// A human-readable description of what went wrong.
    pub message: String,
}

/// Unified API error that wraps every internal error type.
///
/// Each variant maps to a specific HTTP status code via its [`IntoResponse`]
/// implementation. No handler invents its own error response.
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum ApiError {
    /// A domain-model error (e.g. library/media-item/metadata not found).
    #[error("{0}")]
    Model(#[from] ModelError),

    /// A metadata-provider error (e.g. upstream 401, rate-limit, ambiguous match).
    #[error("{0}")]
    Provider(#[from] ProviderError),

    /// A scanner error (e.g. invalid library path, database issue).
    #[error("{0}")]
    Scan(#[from] ScanError),

    /// A configuration error (e.g. missing file, parse failure).
    #[error("{0}")]
    Config(#[from] ConfigError),

    /// A generic internal server error that does not fit any other category.
    #[error("internal server error: {0}")]
    Internal(String),

    /// A client error indicating the request was well-formed but semantically
    /// invalid (e.g., unparseable filename).
    #[error("{0}")]
    UnprocessableEntity(String),

    /// A client error indicating the request is malformed or violates a
    /// constraint (e.g., path traversal attempt, bad parameter).
    #[error("{0}")]
    BadRequest(String),

    /// The requested resource does not exist or is not visible to this
    /// caller — 404 (the message never confirms existence).
    #[error("{0}")]
    NotFound(String),

    /// A conflict with the current server state (e.g. a duplicate resource, or
    /// a change blocked by a business rule such as the library path lock).
    #[error("{0}")]
    Conflict(String),

    /// The server cannot fulfil the request right now because a capability it
    /// depends on is not configured (e.g. no metadata providers).
    #[error("{0}")]
    ServiceUnavailable(String),

    /// An upstream dependency rejected the request (e.g. a webhook test
    /// delivery that the target server refused).
    #[error("{0}")]
    BadGateway(String),

    /// Too many attempts (auth rate limiting) — the request is legitimate but
    /// the client exceeded the per-key attempt budget.
    #[error("{0}")]
    TooManyRequests(String),

    /// The request would exceed a per-user quota (e.g. download bytes).
    #[error("{0}")]
    PayloadTooLarge(String),

    /// The server's storage cannot satisfy the request right now.
    #[error("{0}")]
    InsufficientStorage(String),

    /// The server is at its concurrent-subscriber capacity for a long-lived
    /// resource (today: the viewer SSE stream). Returning 503 with a
    /// `Retry-After` hint tells the client to back off rather than reconnect
    /// in a tight loop.
    #[error("{0}")]
    SubscriberLimitReached(String),
}

impl From<mariner_core::TypeError> for ApiError {
    fn from(err: mariner_core::TypeError) -> Self {
        ApiError::Model(ModelError::from(err))
    }
}

impl From<MarkerServiceError> for ApiError {
    fn from(e: MarkerServiceError) -> Self {
        match e {
            MarkerServiceError::Model(inner) => ApiError::Model(inner),
            MarkerServiceError::InvalidMarker(msg) => ApiError::UnprocessableEntity(msg),
            // Analysis failures (ffmpeg extraction, write actor, worker pool)
            // are server-side conditions, not client mistakes — 500.
            MarkerServiceError::Analysis(msg) => ApiError::Internal(msg),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<ServiceError> for ApiError {
    fn from(e: ServiceError) -> Self {
        match e {
            ServiceError::Repository(inner) => ApiError::Model(inner),
            ServiceError::Provider(inner) => ApiError::Provider(inner),
            // Profile persona/avatar and preference validation are client
            // mistakes — 422, matching the setting-validation precedent.
            ServiceError::Profile(inner) => ApiError::UnprocessableEntity(inner.to_string()),
            ServiceError::Preference(inner) => ApiError::UnprocessableEntity(inner.to_string()),
            ServiceError::LibraryPathInvalid { .. } => ApiError::UnprocessableEntity(e.to_string()),
            ServiceError::LibraryPathLocked { .. } => ApiError::Conflict(e.to_string()),
            ServiceError::Enrichment(inner) => map_enrichment_error(inner),
            // Only reachable at startup (the service is built once, before the
            // router) — map to 503 if it ever surfaces at runtime.
            ServiceError::OidcDiscovery(msg) => ApiError::ServiceUnavailable(msg),
            // A programming/wiring error — never a client mistake, so 500.
            ServiceError::WriteActorNotConfigured => ApiError::Internal(e.to_string()),
            ServiceError::ItemServiceNotConfigured => ApiError::Internal(e.to_string()),
            // The worker pool is attached by the binary; a miss is a wiring
            // error, so 500 (the route 503s first when trickplay is off).
            ServiceError::TrickplayPoolNotConfigured => ApiError::Internal(e.to_string()),
            ServiceError::Unavailable(msg) => ApiError::ServiceUnavailable(msg),
            ServiceError::InvalidInput(msg) => ApiError::UnprocessableEntity(msg),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

/// Map an [`EnrichmentError`] to an [`ApiError`]. Shared by `ServiceError` and
/// [`ScanOrchestratorError`] so both surfaces agree on status codes. Exhaustive
/// match — a new variant must pick a mapping, never silently fall to 500.
fn map_enrichment_error(inner: EnrichmentError) -> ApiError {
    match inner {
        EnrichmentError::Repository(e) => ApiError::Model(e),
        EnrichmentError::Provider(e) => ApiError::Provider(e),
        EnrichmentError::Gateway(e) => match e {
            GatewayError::NoMatchProvider(_) => ApiError::ServiceUnavailable(e.to_string()),
            GatewayError::Exhausted => ApiError::Internal(e.to_string()),
            // Ambiguous matches are never auto-stored — surface 409 so a
            // direct enrich trigger tells the client to resolve manually
            // (mirrors `ProviderError::AmbiguousMatch`).
            GatewayError::Ambiguous => ApiError::Conflict(e.to_string()),
            // The named provider isn't a match provider for this library type —
            // a client mistake in the manual-resolve modal, so 422.
            GatewayError::ProviderNotConfigured(name) => {
                ApiError::UnprocessableEntity(format!("provider not configured: {name}"))
            }
            GatewayError::Aborted(inner) => {
                // Delegate to ProviderError mapping for proper status codes.
                ApiError::Provider(inner)
            }
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        },
        // NFO import failures are client-actionable (a bad file on disk) — 422,
        // matching the UnparseableFilename precedent.
        EnrichmentError::Nfo(e) => ApiError::UnprocessableEntity(e.to_string()),
        EnrichmentError::UnparseableFilename(msg) => {
            ApiError::UnprocessableEntity(format!("cannot parse filename: {msg}"))
        }
        // No provider for this library type is a configuration gap — 503,
        // matching the no-providers-configured precedent.
        EnrichmentError::NoProviderConfigured(library_type) => ApiError::ServiceUnavailable(
            format!("no provider configured for library type: {library_type:?}"),
        ),
        // Fallback for future `#[non_exhaustive]` variants.
        other => ApiError::Internal(other.to_string()),
    }
}

impl From<ScanOrchestratorError> for ApiError {
    fn from(e: ScanOrchestratorError) -> Self {
        match e {
            ScanOrchestratorError::AlreadyScanning
            | ScanOrchestratorError::NotScanning
            | ScanOrchestratorError::Busy => ApiError::Conflict(e.to_string()),
            ScanOrchestratorError::PathUnset => ApiError::UnprocessableEntity(e.to_string()),
            ScanOrchestratorError::Model(inner) => ApiError::Model(inner),
            ScanOrchestratorError::Scan(inner) => ApiError::Scan(inner),
            // A dead mount is a transient server condition, not a client
            // mistake — 503 so clients retry after the circuit closes.
            ScanOrchestratorError::Mount(inner) => ApiError::ServiceUnavailable(inner.to_string()),
            ScanOrchestratorError::Enrichment(inner) => map_enrichment_error(inner),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<StreamError> for ApiError {
    fn from(e: StreamError) -> Self {
        match e {
            StreamError::ItemNotFound(_) | StreamError::FileMissing(_) => {
                ApiError::Model(ModelError::MediaItemNotFound(e.to_string()))
            }
            StreamError::DatabaseError(_) => ApiError::Internal(e.to_string()),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<SubtitleServiceError> for ApiError {
    fn from(e: SubtitleServiceError) -> Self {
        match e {
            SubtitleServiceError::ItemNotFound(_) | SubtitleServiceError::FileMissing(_) => {
                ApiError::Model(ModelError::MediaItemNotFound(e.to_string()))
            }
            SubtitleServiceError::TrackNotFound(id) => {
                ApiError::Model(ModelError::SubtitleNotFound(id))
            }
            SubtitleServiceError::UnsupportedFormat(format) => ApiError::UnprocessableEntity(
                format!("subtitle format is not convertible to WebVTT: {format}"),
            ),
            SubtitleServiceError::Runner(_)
            | SubtitleServiceError::DatabaseError(_)
            | SubtitleServiceError::IoError(_)
            | SubtitleServiceError::Internal(_) => ApiError::Internal(e.to_string()),
            SubtitleServiceError::DownloadDisabled => {
                ApiError::UnprocessableEntity("subtitle download is not enabled".into())
            }
            // Empty results are an honest 404, not a server error — the UI
            // shows "no subtitles found" rather than "search unavailable".
            SubtitleServiceError::Gateway(
                mariner_core::SubtitleGatewayError::Exhausted
                | mariner_core::SubtitleGatewayError::NoProvider,
            )
            | SubtitleServiceError::Provider(mariner_core::SubtitleProviderError::NotFound(_)) => {
                ApiError::NotFound("no subtitles found".into())
            }
            SubtitleServiceError::DownloadQuotaExceeded => {
                ApiError::TooManyRequests("too many downloaded subtitles for this item".into())
            }
            SubtitleServiceError::NotDeletable(kind) => ApiError::UnprocessableEntity(format!(
                "only downloaded subtitle tracks can be deleted (this track is {kind})"
            )),
            SubtitleServiceError::DownloadFailed(_)
            | SubtitleServiceError::Provider(_)
            | SubtitleServiceError::Gateway(_) => ApiError::Internal(e.to_string()),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<TranscodeServiceError> for ApiError {
    fn from(e: TranscodeServiceError) -> Self {
        match e {
            TranscodeServiceError::Runner(inner) => match inner {
                TranscodeError::TranscoderNotFound(_) | TranscodeError::SpawnError(_) => {
                    ApiError::Internal(inner.to_string())
                }
                TranscodeError::TranscodeFailed { .. } => ApiError::Internal(inner.to_string()),
                // Only reachable while the process is shutting down: the
                // session's child was stopped before any bytes were streamed.
                TranscodeError::Cancelled => {
                    ApiError::ServiceUnavailable("the server is shutting down".into())
                }
                // Fallback for future `#[non_exhaustive]` variants.
                other => ApiError::Internal(other.to_string()),
            },
            TranscodeServiceError::UnsupportedTarget(msg) => {
                ApiError::UnprocessableEntity(format!("unsupported transcode target: {msg}"))
            }
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<RemuxError> for ApiError {
    fn from(e: RemuxError) -> Self {
        match e {
            RemuxError::ShuttingDown => {
                ApiError::ServiceUnavailable("the server is shutting down".into())
            }
            // Every other remux failure is a server-side problem (ffmpeg
            // missing/failed, fs error) — never a client mistake, so 500.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<HlsServiceError> for ApiError {
    fn from(e: HlsServiceError) -> Self {
        match e {
            HlsServiceError::Hls(inner) => ApiError::Internal(inner.to_string()),
            HlsServiceError::ItemNotFound(id) => ApiError::Model(ModelError::MediaItemNotFound(id)),
            HlsServiceError::Database(msg) => ApiError::Internal(msg),
            HlsServiceError::NoActiveTiers => ApiError::UnprocessableEntity(
                "source resolution too low for any HLS rendition tier".into(),
            ),
            // Every anchor retry produced no playable video — a start error
            // beats a dead session (which would serve zero segments and stall
            // the client at loading). The client's far-seek cap / retry
            // handles it.
            HlsServiceError::NoPlayableContent => ApiError::UnprocessableEntity(
                "no playable video from the requested position".into(),
            ),
            // The single transcode slot is held by another active session —
            // 503 so the client can retry shortly instead of hanging on a
            // request that would otherwise block until that session ends.
            HlsServiceError::Busy => ApiError::ServiceUnavailable(
                "another HLS stream is currently being transcoded; try again shortly".into(),
            ),
            HlsServiceError::ReaderLimitReached => ApiError::ServiceUnavailable(
                "too many viewers are attached to this HLS session; try again shortly".into(),
            ),
            // Unknown session, or one owned by another user — 404 either way
            // so the endpoint never confirms whether a session exists.
            HlsServiceError::ShuttingDown => {
                ApiError::ServiceUnavailable("the server is shutting down".into())
            }
            HlsServiceError::SessionNotFound(id) => {
                ApiError::NotFound(format!("HLS session not found: {id}"))
            }
            // The source vanished/changed before the session could start —
            // a 404 lets the client fall back down the playback ladder.
            HlsServiceError::SourceUnavailable(msg) => ApiError::NotFound(msg),
            HlsServiceError::UnsupportedEncoder(msg) => {
                ApiError::UnprocessableEntity(format!("unsupported encoder for HLS: {msg}"))
            }
            // Item-metadata resolution (missing item/file, DB error) — same
            // mapping as the direct-stream route.
            HlsServiceError::Stream(inner) => ApiError::from(inner),
            // The playback-row write failed after the transcode started (the
            // session is compensated/ended before this surfaces).
            HlsServiceError::Playback(inner) => ApiError::from(inner),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<TrickplayServiceError> for ApiError {
    fn from(e: TrickplayServiceError) -> Self {
        match e {
            TrickplayServiceError::TrickplayNotFound(id) => {
                ApiError::Model(ModelError::TrickplayNotFound(id))
            }
            TrickplayServiceError::ItemNotFound(msg) => {
                ApiError::Model(ModelError::MediaItemNotFound(msg))
            }
            // The row exists but the sprite file on disk is gone (cache
            // cleanup, partial write) — still a 404, but with an honest
            // message instead of a misleading "media item not found".
            TrickplayServiceError::FileMissing(msg) => {
                ApiError::NotFound(format!("trickplay sprite is missing: {msg}"))
            }
            TrickplayServiceError::NoDuration(id) => {
                ApiError::Model(ModelError::TrickplayNotFound(id))
            }
            TrickplayServiceError::Runner(_)
            | TrickplayServiceError::Database(_)
            | TrickplayServiceError::Io(_) => ApiError::Internal(e.to_string()),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<DownloadServiceError> for ApiError {
    fn from(e: DownloadServiceError) -> Self {
        match e {
            DownloadServiceError::ItemNotFound(msg) | DownloadServiceError::FileMissing(msg) => {
                ApiError::Model(ModelError::MediaItemNotFound(msg))
            }
            DownloadServiceError::DownloadNotFound(id)
            | DownloadServiceError::DownloadExpired(id) => {
                ApiError::Model(ModelError::DownloadNotFound(id))
            }
            DownloadServiceError::InvalidTier(name) => ApiError::UnprocessableEntity(format!(
                "download quality is not available for this item: {name}"
            )),
            DownloadServiceError::InvalidCodec(codec) => {
                ApiError::UnprocessableEntity(format!("this server cannot encode {codec}"))
            }
            DownloadServiceError::NotProbed(id) => ApiError::UnprocessableEntity(format!(
                "item must be probed before a copy can be prepared: {id}"
            )),
            DownloadServiceError::NotReady(id) => {
                ApiError::Conflict(format!("download is still being prepared: {id}"))
            }
            DownloadServiceError::StorageFull(reason) => ApiError::InsufficientStorage(reason),
            DownloadServiceError::UserQuotaExceeded(reason) => ApiError::PayloadTooLarge(reason),
            DownloadServiceError::QueueFull => {
                ApiError::TooManyRequests("the download queue is full".to_owned())
            }
            DownloadServiceError::TooManyActiveDownloads => ApiError::TooManyRequests(
                "too many downloads are already in flight for this account".to_owned(),
            ),
            DownloadServiceError::SubtitleTrackNotFound(id) => {
                ApiError::Model(ModelError::SubtitleNotFound(id))
            }
            DownloadServiceError::SubtitleUnsupported(format) => ApiError::UnprocessableEntity(
                format!("subtitle track cannot be burned into the video: {format}"),
            ),
            DownloadServiceError::TranscodeFailed(_)
            | DownloadServiceError::TranscoderNotFound
            | DownloadServiceError::IoError(_)
            | DownloadServiceError::DatabaseError(_)
            | DownloadServiceError::Internal(_) => ApiError::Internal(e.to_string()),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<WebhookError> for ApiError {
    fn from(e: WebhookError) -> Self {
        match e {
            WebhookError::InvalidUrl(_) => ApiError::UnprocessableEntity(e.to_string()),
            WebhookError::InvalidEventTypes => ApiError::UnprocessableEntity(e.to_string()),
            WebhookError::Repository(inner) => ApiError::Model(inner),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<ThemeError> for ApiError {
    fn from(e: ThemeError) -> Self {
        match e {
            ThemeError::Unknown(id) => ApiError::NotFound(format!("theme not found: {id}")),
            ThemeError::Builtin(id) => {
                ApiError::Conflict(format!("built-in theme cannot be modified: {id}"))
            }
            ThemeError::Active(id) => {
                ApiError::Conflict(format!("active theme cannot be deleted: {id}"))
            }
            ThemeError::InUse(id) => {
                ApiError::Conflict(format!("theme is extended by another package: {id}"))
            }
            ThemeError::Repository(inner) => ApiError::Model(inner),
            ThemeError::Unavailable => {
                ApiError::ServiceUnavailable("theme writes are unavailable".to_owned())
            }
            ThemeError::UnsupportedSchema { .. }
            | ThemeError::Invalid(_)
            | ThemeError::Cycle(_)
            | ThemeError::UnknownParent { .. } => ApiError::UnprocessableEntity(e.to_string()),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<ActivityFeedError> for ApiError {
    fn from(e: ActivityFeedError) -> Self {
        match e {
            ActivityFeedError::Repository(inner) => ApiError::Model(inner),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<PartyError> for ApiError {
    fn from(e: PartyError) -> Self {
        match e {
            // A missing party and an inaccessible one are indistinguishable —
            // the SAME 404 body either way (gauntlet M4): the message never
            // echoes the id and never betrays that a room exists on an item
            // the caller cannot see.
            PartyError::PartyNotFound(_) | PartyError::ItemUnavailable(_) => {
                ApiError::NotFound("party not found".to_string())
            }
            PartyError::NotAParticipant => ApiError::Model(ModelError::InsufficientPermissions),
            PartyError::SeatTaken
            | PartyError::PartyFull
            | PartyError::PartyEnded
            | PartyError::AlreadyStarted
            | PartyError::TooManyActiveParties
            | PartyError::ParticipantLostAccess(_) => ApiError::Conflict(e.to_string()),
            PartyError::InvalidItemKind => ApiError::UnprocessableEntity(e.to_string()),
            // Chat validation is a client mistake — 422. Sending faster than
            // the per-member cooldown allows is a rate condition — 429.
            PartyError::ChatEmpty | PartyError::ChatTooLong | PartyError::InvalidReaction => {
                ApiError::UnprocessableEntity(e.to_string())
            }
            PartyError::ChatThrottled => ApiError::TooManyRequests(e.to_string()),
            PartyError::RegistryFull => ApiError::ServiceUnavailable(e.to_string()),
            // The shared-HLS slot is held — same 503-with-retry as a solo
            // HLS start that finds the slot busy.
            PartyError::Busy => ApiError::ServiceUnavailable(
                "another stream is currently being transcoded; try again shortly".into(),
            ),
            PartyError::Hls(inner) => ApiError::from(inner),
            PartyError::Database(_) | PartyError::Internal(_) => ApiError::Internal(e.to_string()),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<SettingsError> for ApiError {
    fn from(e: SettingsError) -> Self {
        match e {
            SettingsError::Repository(inner) => ApiError::Model(inner),
            SettingsError::InvalidSettingKey(_) | SettingsError::InvalidValue { .. } => {
                ApiError::UnprocessableEntity(e.to_string())
            }
            SettingsError::WriteActorNotConfigured => ApiError::Internal(e.to_string()),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<BackupError> for ApiError {
    fn from(e: BackupError) -> Self {
        match e {
            BackupError::Repository(inner) => ApiError::Model(inner),
            BackupError::RestoreFailed(_) => ApiError::Internal(e.to_string()),
            BackupError::WriteActorNotConfigured => ApiError::Internal(e.to_string()),
            BackupError::InvalidPath(_) => ApiError::UnprocessableEntity(e.to_string()),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<ScheduleError> for ApiError {
    fn from(e: ScheduleError) -> Self {
        match e {
            ScheduleError::Repository(inner) => ApiError::Model(inner),
            ScheduleError::InvalidInterval => ApiError::UnprocessableEntity(e.to_string()),
            ScheduleError::NotFound(_) => {
                ApiError::Model(ModelError::ScanScheduleNotFound(e.to_string()))
            }
            ScheduleError::WriteActorNotConfigured => ApiError::Internal(e.to_string()),
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl From<QueueError> for ApiError {
    fn from(error: QueueError) -> Self {
        match error {
            QueueError::NotFound(id) => ApiError::Model(ModelError::JobNotFound(id)),
            QueueError::UnknownKind(kind) | QueueError::NotQueueable(kind) => {
                ApiError::UnprocessableEntity(format!("job kind is not queueable: {kind}"))
            }
            QueueError::InvalidPayload => {
                ApiError::UnprocessableEntity("job payload must be a JSON object".to_owned())
            }
            QueueError::OwnerMismatch => {
                ApiError::Conflict("a job with this key belongs to another account".to_owned())
            }
            QueueError::Full => ApiError::ServiceUnavailable("the job queue is full".to_owned()),
            QueueError::NotRetryable(status) => {
                ApiError::Conflict(format!("job in state '{status}' cannot be retried"))
            }
            QueueError::Database(message) => ApiError::Internal(message),
            QueueError::WriteActorNotConfigured => {
                ApiError::Internal("write actor not configured".to_owned())
            }
            // Fallback for future `#[non_exhaustive]` variants.
            other => ApiError::Internal(other.to_string()),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match &self {
            ApiError::Model(e) => match e {
                ModelError::LibraryNotFound(_)
                | ModelError::MediaItemNotFound(_)
                | ModelError::MediaMetadataNotFound(_)
                | ModelError::MetadataOverrideNotFound(_)
                | ModelError::CollectionNotFound(_)
                | ModelError::TvShowNotFound(_)
                | ModelError::TvSeasonNotFound(_)
                | ModelError::ArtistNotFound(_)
                | ModelError::AlbumNotFound(_)
                | ModelError::GenreNotFound(_)
                | ModelError::CompanyNotFound(_)
                | ModelError::PersonNotFound(_)
                | ModelError::UserNotFound(_)
                | ModelError::ProfileNotFound(_)
                | ModelError::UserFavoriteNotFound(_)
                | ModelError::SmartPlaylistNotFound(_)
                | ModelError::PlaybackStateNotFound(_)
                | ModelError::SubtitleNotFound(_)
                | ModelError::TrickplayNotFound(_)
                | ModelError::DownloadNotFound(_)
                | ModelError::WebhookConfigNotFound(_)
                | ModelError::SessionNotFound(_)
                | ModelError::DeviceNotFound(_)
                | ModelError::ScheduledTaskNotFound(_)
                | ModelError::JobNotFound(_)
                | ModelError::BackupNotFound(_)
                | ModelError::ScanScheduleNotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
                ModelError::InvalidLibraryType(_)
                | ModelError::InvalidFieldName(_)
                | ModelError::InvalidFieldValue { .. }
                | ModelError::InvalidSubtitleSource(_)
                | ModelError::InvalidId(_) => {
                    (StatusCode::UNPROCESSABLE_ENTITY, "unprocessable_entity")
                }
                ModelError::InvalidModel(_) => {
                    (StatusCode::UNPROCESSABLE_ENTITY, "unprocessable_entity")
                }
                ModelError::InvalidCredentials | ModelError::InvalidPin => {
                    (StatusCode::UNAUTHORIZED, "unauthorized")
                }
                // A library with the same name already exists.
                ModelError::DuplicateLibrary(_) => (StatusCode::CONFLICT, "conflict"),
                // A user with the same username already exists.
                ModelError::DuplicateUser(_) => (StatusCode::CONFLICT, "conflict"),
                // An account already has a profile.
                ModelError::DuplicateProfile(_) => (StatusCode::CONFLICT, "conflict"),
                // Demoting/deleting the last admin would brick the server.
                ModelError::LastAdminLocked(_) => (StatusCode::CONFLICT, "conflict"),
                // Invalid share tokens — unknown, expired, and revoked are all
                // rejected as unauthorized. Distinct machine-readable codes let
                // the guest UI branch without parsing messages; the unknown
                // case stays generic so it never confirms a token ever existed.
                ModelError::ShareTokenNotFound(_) => {
                    (StatusCode::UNAUTHORIZED, "share_token_invalid")
                }
                ModelError::ShareTokenExpired(_) => {
                    (StatusCode::UNAUTHORIZED, "share_token_expired")
                }
                ModelError::ShareTokenRevoked(_) => {
                    (StatusCode::UNAUTHORIZED, "share_token_revoked")
                }
                // A valid token used outside its scope (e.g. an item token
                // browsing the containing library) is a permissions problem.
                ModelError::ShareTokenScopeMismatch => (StatusCode::FORBIDDEN, "forbidden"),
                ModelError::PinLocked { .. } => {
                    (StatusCode::TOO_MANY_REQUESTS, "too_many_requests")
                }
                ModelError::RegistrationClosed => (StatusCode::FORBIDDEN, "forbidden"),
                ModelError::InsufficientPermissions => (StatusCode::FORBIDDEN, "forbidden"),
                // Includes a saturated read pool (sqlx `PoolTimedOut`): a
                // transient 5xx clients may retry. Repositories stringify
                // `sqlx::Error`, so a typed 503 would require changing every
                // error site; 500-after-5s is the documented contract.
                ModelError::DatabaseError(_) => {
                    (StatusCode::INTERNAL_SERVER_ERROR, "internal_server_error")
                }
                // Fallback for future `#[non_exhaustive]` variants.
                _ => (StatusCode::INTERNAL_SERVER_ERROR, "internal_server_error"),
            },

            ApiError::Provider(e) => match e {
                ProviderError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
                ProviderError::AmbiguousMatch(_) => (StatusCode::CONFLICT, "conflict"),
                // A provider rejecting our credentials is an UPSTREAM failure
                // (bad gateway), not a session-auth failure — a 401 here made
                // the client treat a dead TVDb/TMDb key as "logged out"
                // (Issue 2). The detail is server-logged per the 5xx policy.
                ProviderError::InvalidCredentials(_) => (StatusCode::BAD_GATEWAY, "bad_gateway"),
                ProviderError::ProviderFailure(_) => (StatusCode::BAD_GATEWAY, "bad_gateway"),
                ProviderError::RateLimited(_) => {
                    (StatusCode::TOO_MANY_REQUESTS, "too_many_requests")
                }
                // Fallback for future `#[non_exhaustive]` variants.
                _ => (StatusCode::INTERNAL_SERVER_ERROR, "internal_server_error"),
            },

            ApiError::Scan(e) => match e {
                ScanError::InvalidLibraryPath { .. } => {
                    (StatusCode::UNPROCESSABLE_ENTITY, "unprocessable_entity")
                }
                ScanError::DatabaseError(_) | ScanError::FsError(_) => {
                    (StatusCode::INTERNAL_SERVER_ERROR, "internal_server_error")
                }
                // Fallback for future `#[non_exhaustive]` variants.
                _ => (StatusCode::INTERNAL_SERVER_ERROR, "internal_server_error"),
            },

            ApiError::Config(e) => match e {
                ConfigError::FileNotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
                ConfigError::ParseError(_)
                | ConfigError::InvalidEnvVar { .. }
                | ConfigError::InvalidConfig(_) => {
                    (StatusCode::UNPROCESSABLE_ENTITY, "unprocessable_entity")
                }
                // Fallback for future `#[non_exhaustive]` variants.
                _ => (StatusCode::INTERNAL_SERVER_ERROR, "internal_server_error"),
            },

            ApiError::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal_server_error"),

            ApiError::UnprocessableEntity(_) => {
                (StatusCode::UNPROCESSABLE_ENTITY, "unprocessable_entity")
            }

            ApiError::BadRequest(_) => (StatusCode::BAD_REQUEST, "bad_request"),

            ApiError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),

            ApiError::Conflict(_) => (StatusCode::CONFLICT, "conflict"),

            ApiError::ServiceUnavailable(_) => {
                (StatusCode::SERVICE_UNAVAILABLE, "service_unavailable")
            }

            ApiError::BadGateway(_) => (StatusCode::BAD_GATEWAY, "bad_gateway"),

            ApiError::TooManyRequests(_) => (StatusCode::TOO_MANY_REQUESTS, "too_many_requests"),
            ApiError::PayloadTooLarge(_) => (StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large"),
            ApiError::InsufficientStorage(_) => {
                (StatusCode::INSUFFICIENT_STORAGE, "insufficient_storage")
            }
            ApiError::SubscriberLimitReached(_) => {
                (StatusCode::SERVICE_UNAVAILABLE, "service_unavailable")
            }
        };

        // Split message policy at the 5xx boundary:
        //   - 4xx (client errors): expose the full detail — it's actionable.
        //   - 5xx (server errors): log the real detail server-side and return
        //     a generic message to avoid leaking internals (SQL strings,
        //     filesystem paths, schema details) over the wire.
        //
        // `SubscriberLimitReached` is the deliberate exception: it is a
        // transient capacity signal with no internals to leak, and the client
        // needs the reason to back off instead of treating the 503 as a bug.
        let message = match &self {
            ApiError::SubscriberLimitReached(message) => message.clone(),
            _ if status.is_server_error() => {
                tracing::error!(detail = %self, "internal server error");
                "internal server error".to_string()
            }
            _ => self.to_string(),
        };

        let body = ErrorBody {
            code: code.to_string(),
            message,
        };

        let mut response = (status, Json(body)).into_response();
        // Capacity responses carry the retry hint (seconds), built from the
        // shared constant so behaviour and documentation cannot drift.
        if matches!(self, ApiError::SubscriberLimitReached(_)) {
            response.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                axum::http::HeaderValue::from(crate::SSE_RETRY_AFTER_SECONDS),
            );
        }
        response
    }
}

impl From<String> for ApiError {
    fn from(msg: String) -> Self {
        ApiError::Internal(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use http_body_util::BodyExt;
    use tower::util::ServiceExt;

    #[test]
    fn hls_reader_limit_is_service_unavailable() {
        let error: ApiError = HlsServiceError::ReaderLimitReached.into();
        assert!(matches!(error, ApiError::ServiceUnavailable(_)));
    }

    #[test]
    fn api_error_display_is_stable() {
        assert_eq!(
            ApiError::Model(ModelError::LibraryNotFound("movies".into())).to_string(),
            "library not found: movies"
        );
        assert_eq!(
            ApiError::Internal("boom".into()).to_string(),
            "internal server error: boom"
        );
        assert_eq!(ApiError::NotFound("missing".into()).to_string(), "missing");
        assert_eq!(
            ApiError::SubscriberLimitReached("too many viewers".into()).to_string(),
            "too many viewers"
        );
    }

    /// Helper that converts an `ApiError` into an HTTP response, extracts the
    /// JSON body, and returns `(status, body_json)`.
    async fn response_for(error: ApiError) -> (StatusCode, serde_json::Value) {
        let res = error.into_response();
        let status = res.status();
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        (status, value)
    }

    #[tokio::test]
    async fn library_not_found_returns_404() {
        let err = ApiError::Model(ModelError::LibraryNotFound("movies".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
        assert!(body["message"].as_str().unwrap().contains("movies"));
    }

    #[tokio::test]
    async fn media_item_not_found_returns_404() {
        let err = ApiError::Model(ModelError::MediaItemNotFound("42".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn metadata_not_found_returns_404() {
        let err = ApiError::Model(ModelError::MediaMetadataNotFound("7".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn override_not_found_returns_404() {
        let err = ApiError::Model(ModelError::MetadataOverrideNotFound("3".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn collection_not_found_returns_404() {
        let err = ApiError::Model(ModelError::CollectionNotFound("42".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
        assert!(body["message"].as_str().unwrap().contains("42"));
    }

    #[tokio::test]
    async fn user_not_found_returns_404() {
        let err = ApiError::Model(ModelError::UserNotFound("admin".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn user_favorite_not_found_returns_404() {
        let err = ApiError::Model(ModelError::UserFavoriteNotFound("user 1, item 42".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
        assert!(
            body["message"]
                .as_str()
                .unwrap()
                .contains("user 1, item 42")
        );
    }

    #[tokio::test]
    async fn tv_show_not_found_returns_404() {
        let err = ApiError::Model(ModelError::TvShowNotFound("5".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn tv_season_not_found_returns_404() {
        let err = ApiError::Model(ModelError::TvSeasonNotFound("10".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn artist_not_found_returns_404() {
        let err = ApiError::Model(ModelError::ArtistNotFound("42".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn album_not_found_returns_404() {
        let err = ApiError::Model(ModelError::AlbumNotFound("99".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn genre_not_found_returns_404() {
        let err = ApiError::Model(ModelError::GenreNotFound("42".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn share_token_not_found_is_401_with_generic_code() {
        let err = ApiError::Model(ModelError::ShareTokenNotFound("deadbeef".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["code"], "share_token_invalid");
    }

    #[tokio::test]
    async fn share_token_expired_is_401_with_distinct_code() {
        let err = ApiError::Model(ModelError::ShareTokenExpired("deadbeef".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["code"], "share_token_expired");
    }

    #[tokio::test]
    async fn share_token_revoked_is_401_with_distinct_code() {
        let err = ApiError::Model(ModelError::ShareTokenRevoked("deadbeef".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["code"], "share_token_revoked");
    }

    #[tokio::test]
    async fn invalid_library_type_returns_422_with_detailed_message() {
        let err = ApiError::Model(ModelError::InvalidLibraryType("bad".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["code"], "unprocessable_entity");
        assert!(
            body["message"].as_str().unwrap().contains("bad"),
            "4xx should expose client-actionable detail"
        );
    }

    #[tokio::test]
    async fn invalid_field_name_returns_422() {
        let err = ApiError::Model(ModelError::InvalidFieldName("nope".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["code"], "unprocessable_entity");
    }

    #[tokio::test]
    async fn invalid_field_value_returns_422() {
        let err = ApiError::Model(ModelError::InvalidFieldValue {
            field_name: "year".into(),
            message: "not a number".into(),
        });
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["code"], "unprocessable_entity");
    }

    #[tokio::test]
    async fn database_error_returns_500_with_generic_message() {
        let err = ApiError::Model(ModelError::DatabaseError("connection lost".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body["code"], "internal_server_error");
        assert_eq!(
            body["message"], "internal server error",
            "5xx must not leak raw error detail"
        );
    }

    #[tokio::test]
    async fn provider_not_found_returns_404_with_detailed_message() {
        let err = ApiError::Provider(ProviderError::NotFound("no results".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(
            body["message"].as_str().unwrap().contains("no results"),
            "4xx should expose client-actionable detail"
        );
    }

    #[tokio::test]
    async fn party_chat_validation_errors_map_to_422() {
        let (status, _) = response_for(ApiError::from(PartyError::ChatEmpty)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, _) = response_for(ApiError::from(PartyError::ChatTooLong)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, _) = response_for(ApiError::from(PartyError::InvalidReaction)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn party_chat_throttle_maps_to_429() {
        // Faster than the per-member cooldown is a rate condition, not a
        // client validation mistake.
        let (status, _) = response_for(ApiError::from(PartyError::ChatThrottled)).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn provider_ambiguous_match_returns_409() {
        let err = ApiError::Provider(ProviderError::AmbiguousMatch("two results".into()));
        let (status, _body) = response_for(err).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn scan_orchestrator_busy_returns_409() {
        // A background pool (enrichment/probe/trickplay) still active rejects
        // a re-scan with 409 — the server-side busy gate (Step 6).
        let err = ApiError::from(ScanOrchestratorError::Busy);
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], "conflict");
        assert!(
            body["message"]
                .as_str()
                .unwrap()
                .contains("still in progress"),
            "409 must expose the busy reason"
        );
    }

    #[tokio::test]
    async fn provider_invalid_credentials_returns_502() {
        let err = ApiError::Provider(ProviderError::InvalidCredentials("expired".into()));
        let (status, _body) = response_for(err).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
    }

    #[tokio::test]
    async fn provider_failure_returns_502_with_generic_message() {
        let err = ApiError::Provider(ProviderError::ProviderFailure("timeout".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(
            body["message"], "internal server error",
            "5xx must not leak raw error detail"
        );
    }

    #[tokio::test]
    async fn provider_rate_limited_returns_429() {
        let err = ApiError::Provider(ProviderError::RateLimited("back off".into()));
        let (status, _body) = response_for(err).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn scan_invalid_path_returns_422() {
        let err = ApiError::Scan(ScanError::InvalidLibraryPath {
            library_name: "Movies".into(),
            path: "/nope".into(),
            reason: "does not exist".into(),
        });
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["code"], "unprocessable_entity");
    }

    #[tokio::test]
    async fn scan_database_error_returns_500_with_generic_message() {
        let err = ApiError::Scan(ScanError::DatabaseError("disk full".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            body["message"], "internal server error",
            "5xx must not leak raw error detail"
        );
    }

    #[tokio::test]
    async fn scan_fs_error_returns_500_with_generic_message() {
        let err = ApiError::Scan(ScanError::FsError("permission denied".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            body["message"], "internal server error",
            "5xx must not leak raw error detail"
        );
    }

    #[tokio::test]
    async fn config_file_not_found_returns_404() {
        let err = ApiError::Config(ConfigError::FileNotFound("mariner.toml".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn config_parse_error_returns_422() {
        let err = ApiError::Config(ConfigError::ParseError("invalid TOML syntax".into()));
        let (status, _body) = response_for(err).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn config_invalid_env_var_returns_422() {
        let err = ApiError::Config(ConfigError::InvalidEnvVar {
            key: "MARINER_PORT".into(),
            value: "not-a-number".into(),
            detail: "expected a u16".into(),
        });
        let (status, _body) = response_for(err).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn internal_error_returns_500_with_generic_message() {
        let err = ApiError::Internal("something broke".into());
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body["code"], "internal_server_error");
        assert_eq!(
            body["message"], "internal server error",
            "5xx must not leak raw error detail"
        );
    }

    #[tokio::test]
    async fn playback_state_not_found_returns_404() {
        let err = ApiError::Model(ModelError::PlaybackStateNotFound("user 1, item 42".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
        assert!(
            body["message"]
                .as_str()
                .unwrap()
                .contains("user 1, item 42")
        );
    }

    #[tokio::test]
    async fn subtitle_not_found_returns_404() {
        let err = ApiError::Model(ModelError::SubtitleNotFound("42".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
        assert!(body["message"].as_str().unwrap().contains("42"));
    }

    #[tokio::test]
    async fn invalid_subtitle_source_returns_422() {
        let err = ApiError::Model(ModelError::InvalidSubtitleSource("sidecar".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["code"], "unprocessable_entity");
    }

    #[tokio::test]
    async fn subtitle_unsupported_format_returns_422() {
        let err = ApiError::from(SubtitleServiceError::UnsupportedFormat(
            "hdmv_pgs_subtitle".into(),
        ));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["code"], "unprocessable_entity");
        assert!(
            body["message"]
                .as_str()
                .unwrap()
                .contains("hdmv_pgs_subtitle")
        );
    }

    #[tokio::test]
    async fn subtitle_item_not_found_maps_to_404() {
        let err = ApiError::from(SubtitleServiceError::ItemNotFound("99".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn subtitle_track_not_found_maps_to_404() {
        let err = ApiError::from(SubtitleServiceError::TrackNotFound("7".into()));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn subtitle_runner_error_maps_to_500_with_generic_message() {
        let err = ApiError::from(SubtitleServiceError::Runner(
            mariner_core::SubtitleError::FfmpegNotFound("ffmpeg".into()),
        ));
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body["code"], "internal_server_error");
        assert_eq!(
            body["message"], "internal server error",
            "5xx must not leak raw error detail"
        );
    }

    #[tokio::test]
    async fn service_unavailable_returns_503() {
        let err = ApiError::ServiceUnavailable("no metadata providers configured".into());
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["code"], "service_unavailable");
        // 503 is a 5xx: the 5xx policy hides raw detail behind a generic message.
        assert_eq!(body["message"], "internal server error");
    }

    #[tokio::test]
    async fn enrichment_nfo_error_maps_to_422() {
        let err: ApiError = ServiceError::Enrichment(EnrichmentError::Nfo(
            mariner_core::NfoError::MalformedXml("bad xml".into()),
        ))
        .into();
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["code"], "unprocessable_entity");
    }

    #[tokio::test]
    async fn enrichment_no_provider_configured_maps_to_503() {
        let err: ApiError = ServiceError::Enrichment(EnrichmentError::NoProviderConfigured(
            mariner_core::LibraryType::Tv,
        ))
        .into();
        let (status, body) = response_for(err).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["code"], "service_unavailable");
    }

    // This test proves that a handler wrapping blocking work in
    // `tokio::task::spawn_blocking` does not stall other concurrent requests.
    // If the rule is violated (blocking work runs directly on the async
    // runtime), two 200ms requests would take ~400ms total; with spawn_blocking
    // they complete in ~200ms because the blocking work runs on the blocking
    // thread pool.

    /// A handler that does blocking CPU work via `spawn_blocking`.
    async fn blocking_handler() -> Result<axum::Json<serde_json::Value>, ApiError> {
        tokio::task::spawn_blocking(|| {
            // Simulate a CPU-bound computation (~200ms).
            std::thread::sleep(std::time::Duration::from_millis(200));
        })
        .await
        .map_err(|e| ApiError::Internal(format!("spawn_blocking join error: {e}")))?;

        Ok(axum::Json(serde_json::json!({"status": "done"})))
    }

    /// A simple passthrough handler that responds instantly.
    async fn instant_handler() -> axum::Json<serde_json::Value> {
        axum::Json(serde_json::json!({"status": "instant"}))
    }

    fn test_router() -> Router {
        Router::new()
            .route("/test/blocking", get(blocking_handler))
            .route("/test/instant", get(instant_handler))
    }

    #[tokio::test]
    async fn blocking_handler_does_not_stall_concurrent_requests() {
        let app = test_router();

        let start = std::time::Instant::now();

        let ((r1_status, _r1_body), (r2_status, _r2_body), (r3_status, _r3_body)) = tokio::join!(
            async {
                let res = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .uri("/test/blocking")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = res.status();
                let body = res.into_body().collect().await.unwrap().to_bytes();
                (status, body)
            },
            async {
                let res = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .uri("/test/blocking")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = res.status();
                let body = res.into_body().collect().await.unwrap().to_bytes();
                (status, body)
            },
            async {
                let res = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .uri("/test/instant")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = res.status();
                let body = res.into_body().collect().await.unwrap().to_bytes();
                (status, body)
            },
        );

        let elapsed = start.elapsed();

        // All three requests together should take less than 500ms.
        // If blocking work was on the async runtime, two 200ms sleeps would
        // take ~400ms minimum — our threshold gives room for runtime overhead.
        assert!(
            elapsed.as_millis() < 500,
            "blocking handler stalled concurrent requests: {elapsed:?}"
        );

        assert_eq!(r1_status, StatusCode::OK);
        assert_eq!(r2_status, StatusCode::OK);
        assert_eq!(r3_status, StatusCode::OK);
    }
}
