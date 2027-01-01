//! Mariner API: Axum HTTP layer, streaming endpoints, and the OpenAPI spec.
//! Routes live under `/api/v1/...` with shared state injected via Axum's `State`
//! extractor; the spec is generated at compile time from utoipa attributes.

#![cfg_attr(test, allow(clippy::panic))]
pub mod error;
pub mod events;
pub mod middleware;
pub mod routes;

#[cfg(test)]
pub mod test_helpers;

#[cfg(test)]
mod listing_payload_tests;

use crate::error::ErrorBody;
use crate::events::LoggingSubscriber;
use crate::middleware::ForwardedHeadersLayer;
use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, Response, StatusCode};
use mariner_core::Mechanism;
use mariner_core::config_store::ConfigStore;
use mariner_core::events::EventBus;
use mariner_core::scanner::ScanOrchestratorService;
use mariner_core::services::ops::installation::InstallationService;
use mariner_core::services::{
    ActivityFeedService, AuthService, BackupService, BrowseService, CollectionService,
    DeviceService, DownloadService, DuplicateService, EnrichmentService, ExecutorRegistry,
    FavoriteService, GenreService, HlsService, HomeService, ImageService, ItemService,
    LibraryService, MarkerService, MusicService, OidcService, OverrideService, PartyRegistry,
    PartyService, PersonService, PlaybackService, ProbeService, ProfileService, QueueService,
    RemuxService, ScheduleService, SchedulerService, SearchService, SettingsService, ShareService,
    ShowService, SmartPlaylistService, StorageDirs, StreamService, SubtitleService, SystemService,
    TechnicalInfoService, ThemeRegistry, ThemeService, TranscodeService, TrickplayService,
    UserService, WebhookService,
};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tower::ServiceBuilder;
use tower_http::ServiceBuilderExt;
use tower_http::classify::ServerErrorsFailureClass;
use tower_http::request_id::{MakeRequestUuid, RequestId};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use tracing::{Span, info_span};
use utoipa::OpenApi;
use utoipa_scalar::{Scalar, Servable};

/// Maximum inbound request-body size accepted by the API, in bytes.
///
/// 2 MiB — the Axum default, pinned here so the bound is explicit and
/// reviewable. Every JSON/configuration payload the API accepts is far
/// smaller than this; media bytes travel in *responses* (Range/stream/HLS),
/// never in request bodies. Bodies above the limit are rejected with
/// `413 Payload Too Large` by the extractor, so the server never buffers an
/// unbounded body.
pub const MAX_REQUEST_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Maximum number of concurrent `GET /api/v1/events` SSE subscribers.
///
/// Each open stream holds one permit for its entire lifetime. At the cap the
/// route answers `503` with `Retry-After` instead of opening another
/// unbounded long-lived connection (the broadcast channel itself is already
/// bounded; this bounds the number of receivers).
pub const MAX_SSE_SUBSCRIBERS: usize = 64;

/// Per-account SSE quota, below the global cap. A single signed-in account
/// may hold a handful of tabs/devices; it must not be able to occupy every
/// global slot and 503 every other viewer.
pub const MAX_SSE_SUBSCRIBERS_PER_USER: usize = 8;

/// `Retry-After` value (seconds) advertised when the SSE subscriber cap is
/// reached.
pub const SSE_RETRY_AFTER_SECONDS: u64 = 5;

/// Global + per-account SSE subscriber accounting.
///
/// The global cap bounds the process; the per-account cap ensures one signed-in
/// user cannot occupy every slot and deny events to every other viewer. A
/// permit holds both: dropping the stream releases both counters.
#[derive(Clone)]
pub struct SseLimits {
    global: Arc<Semaphore>,
    per_user: Arc<Mutex<HashMap<mariner_core::UserId, usize>>>,
    max_per_user: usize,
}

/// One SSE subscriber's permits. Dropping it releases the global slot and the
/// account's slot.
pub struct SsePermit {
    _global: OwnedSemaphorePermit,
    user_id: mariner_core::UserId,
    per_user: Arc<Mutex<HashMap<mariner_core::UserId, usize>>>,
}

impl SseLimits {
    pub fn new(global_max: usize, max_per_user: usize) -> Self {
        Self {
            global: Arc::new(Semaphore::new(global_max)),
            per_user: Arc::new(Mutex::new(HashMap::new())),
            max_per_user: max_per_user.max(1),
        }
    }

    pub fn try_acquire(&self, user_id: &mariner_core::UserId) -> Option<SsePermit> {
        let global = self.global.clone().try_acquire_owned().ok()?;
        {
            let mut counts = self
                .per_user
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let count = counts.get(user_id).copied().unwrap_or(0);
            if count >= self.max_per_user {
                return None;
            }
            counts.insert(user_id.clone(), count + 1);
        }
        Some(SsePermit {
            _global: global,
            user_id: user_id.clone(),
            per_user: self.per_user.clone(),
        })
    }
}

impl Drop for SsePermit {
    fn drop(&mut self) {
        let mut counts = self
            .per_user
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match counts.get(&self.user_id).copied() {
            Some(n) if n > 1 => {
                counts.insert(self.user_id.clone(), n - 1);
            }
            Some(_) => {
                counts.remove(&self.user_id);
            }
            None => {}
        }
    }
}

/// The Scalar API-reference standalone bundle, vendored so the docs page
/// works without any CDN dependency and the strict CSP (no remote scripts)
/// stays intact.
///
/// Source: `@scalar/api-reference@1.66.1/dist/browser/standalone.js` fetched
/// from jsDelivr on 2026-08-22; sha256
/// `67bd475b6406254b771aff89ec36a4dd8ceceec141136dd1c8d6e50ebe57f128`.
const SCALAR_STANDALONE_JS: &str = include_str!("../res/scalar-api-reference@1.66.1.min.js");

/// Docs-page template — mirrors utoipa-scalar's default (`$spec` is replaced
/// with the spec JSON by [`Scalar::to_html`]) but loads the standalone bundle
/// from our own origin instead of `cdn.jsdelivr.net`.
const SCALAR_DOCS_HTML: &str = r#"<!doctype html>
<html>
<head>
    <title>Mariner API docs</title>
    <meta charset="utf-8"/>
    <meta
            name="viewport"
            content="width=device-width, initial-scale=1"/>
</head>
<body>

<div id="api-reference" data-url="/api/v1/openapi.json"></div>
<script src="/api/v1/docs/scalar.js"></script>
</body>
</html>"#;

/// OpenAPI description covering the session-token lifecycle shared by the
/// Bearer header and the session cookie.
const API_DESCRIPTION: &str = "\
## Authentication

Most endpoints require a Mariner session. Obtain one with `POST /api/v1/auth/login` \
(or `POST /api/v1/auth/register` during first-run setup, or the OIDC login flow). \
Login and registration return the opaque session token in the JSON body \
(`AuthResponse.token`) and set the same token in the `HttpOnly`, `Secure`, \
`SameSite=Lax` `mariner_session` cookie; the OIDC callback establishes the cookie only.

For TV sign-in, POST to `/api/v1/auth/device/start` without credentials. Show the \
user code beside a QR containing only the server origin plus `/connect`. After \
an authenticated viewer confirms the code via `/api/v1/auth/device/approve`, \
POST the private device code to `/api/v1/auth/device/poll` at the advertised \
interval. Only the successful poll returns `AuthResponse.token`, without cookies. \
Restart pairing after expiry, rejection or a lost successful response.

Clients authenticate with either credential:

- `Authorization: Bearer <token>` — preferred for native clients and API consumers.
  A `Bearer` header is authoritative when present and never falls back to the cookie.
- `mariner_session=<token>` cookie — used by the web app.

Both credentials resolve the same server-side session and are subject to the same \
expiry and revocation rules. Sessions expire after 72 hours by default, configurable \
with `[auth] session_expiry_hours`. `POST /api/v1/auth/logout` destroys the current \
session. `DELETE /api/v1/me/sessions` ends all of the caller's sessions, including \
the current one. Revoking a session (`DELETE /api/v1/me/sessions/{id}`, \
`DELETE /api/v1/sessions/{id}`, `DELETE /api/v1/sessions`, or device revocation) and \
changing the password invalidate the affected tokens on the next request. There is no \
refresh token: after expiry or revocation, sign in again. On routes that require \
authentication, missing, malformed, expired, and revoked tokens all return `401` with \
`{\"code\":\"unauthorized\",\"message\":\"authentication required\"}`.";

/// Adds the two session security schemes (`bearerAuth` and `cookieAuth`) to the
/// generated OpenAPI components; utoipa's derive only emits schemas/responses.
struct SessionSecurityAddon;

impl utoipa::Modify for SessionSecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{
            ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme,
        };

        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "playbackGrant",
            SecurityScheme::ApiKey(ApiKey::Query(ApiKeyValue::with_description(
                "grant",
                "Opaque per-item playback secret. Keep the URL out of logs.",
            ))),
        );
        for (scheme, description) in [
            (
                "downloadReadiness",
                "Readiness bearer from a 202 download ticket response; only for the corresponding readiness GET.",
            ),
            (
                "downloadTransfer",
                "Transfer bearer from a 200 download ticket response; only for the corresponding attachment transfer.",
            ),
        ] {
            components.add_security_scheme(
                scheme,
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .description(Some(description))
                        .build(),
                ),
            );
        }
        components.add_security_scheme(
            "bearerAuth",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .description(Some(
                        "Opaque session token from `POST /api/v1/auth/login` or \
                         `POST /api/v1/auth/register`, sent as `Authorization: Bearer <token>`.",
                    ))
                    .build(),
            ),
        );
        components.add_security_scheme(
            "cookieAuth",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::with_description(
                "mariner_session",
                "Opaque session token set as the `mariner_session` HttpOnly cookie by login, \
                 registration, or the OIDC callback.",
            ))),
        );
    }
}

/// Compile-time OpenAPI specification for the Mariner API.
///
/// Generated by utoipa's proc macros from `#[utoipa::path]` annotations
/// on every handler — no build script or external tool involved.
#[derive(OpenApi)]
#[openapi(
    info(description = API_DESCRIPTION),
    modifiers(&SessionSecurityAddon),
    security(
        ("bearerAuth" = []),
        ("cookieAuth" = [])
    ),
    paths(
        routes::health::health_check,
        routes::health::health_live,
        routes::health::health_ready,
        routes::libraries::list_libraries,
        routes::libraries::create_library,
        routes::libraries::get_library,
        routes::libraries::update_library,
        routes::libraries::delete_library,
        routes::libraries::detect_folders,
        routes::libraries::get_library_items,
        routes::scan::start_scan,
        routes::scan::cancel_scan,
        routes::genres::list_genres,
        routes::genres::get_genre,
        routes::genres::get_genre_items,
        routes::people::list_people,
        routes::people::get_person,
        routes::people::get_person_credits,
        routes::home::get_home,
        routes::browse::browse_entries,
        routes::browse::browse_favorites,
        routes::items::get_item,
        routes::items::related_movies,
        routes::images::get_item_image,
        routes::images::get_show_image,
        routes::images::get_season_image,
        routes::images::get_person_image,
        routes::images::list_item_images,
        routes::images::get_item_image_variant,
        routes::images::select_item_image,
        routes::search::global_search,
        routes::smart_playlists::create_playlist,
        routes::smart_playlists::list_playlists,
        routes::smart_playlists::get_playlist,
        routes::smart_playlists::update_playlist,
        routes::smart_playlists::delete_playlist,
        routes::smart_playlists::get_playlist_items,
        routes::collections::list_collections,
        routes::collections::create_collection,
        routes::collections::get_collection,
        routes::collections::update_collection,
        routes::collections::delete_collection,
        routes::collections::get_collection_items,
        routes::collections::add_collection_item,
        routes::collections::remove_collection_item,
        routes::favorites::list_favorites,
        routes::favorites::add_favorite,
        routes::favorites::remove_favorite,
        routes::overrides::get_metadata,
        routes::overrides::apply_override,
        routes::overrides::clear_override,
        routes::technical_info::get_technical_info,
        routes::markers::get_markers,
        routes::markers::update_markers,
        routes::markers::get_markers_status,
        routes::markers::analyze_markers,
        routes::shows::list_shows,
        routes::shows::list_shows_page,
        routes::shows::related_shows,
        routes::shows::get_show,
        routes::shows::get_show_seasons,
        routes::shows::get_show_items,
        routes::shows::enrich_show,
        routes::shows::get_season,
        routes::shows::get_season_items,
        routes::music::list_artists,
        routes::music::list_artists_page,
        routes::music::get_artist,
        routes::music::get_artist_albums,
        routes::music::get_artist_albums_page,
        routes::music::get_artist_items,
        routes::music::get_album,
        routes::music::get_album_items,
        routes::playback::update_playback_state,
        routes::playback::sync::get_playback_sync,
        routes::playback::sync::launch_playback_sync,
        routes::playback::sync::put_playback_sync,
        routes::playback::sync::playback_snapshots,
        routes::playback::get_playback_state,
        routes::playback::get_continue_watching,
        routes::playback::get_next_up,
        routes::playback::get_previous_episode,
        routes::enrichment::enrich_item,
        routes::bulk::enqueue_bulk,
        routes::bulk::preview_apply,
        routes::bulk::pending_page,
        routes::subtitles::list_subtitles,
        routes::subtitles::search_subtitles,
        routes::subtitles::download_subtitle,
        routes::subtitles::preview_subtitle,
        routes::subtitles::serve_subtitle,
        routes::subtitles::delete_subtitle,
        routes::trickplay::get_trickplay_manifest,
        routes::trickplay::get_trickplay_sprite,
        routes::trickplay::get_trickplay_status,
        routes::stream::stream_item,
        routes::playback_grants::issue,
        routes::playback_grants::renew,
        routes::playback_grants::revoke,
        routes::playback_grants::play,
        routes::playback_grants::probe,
        routes::hls::start_hls_session,
        routes::hls::end_hls_session,
        routes::hls::serve_hls_file,
        routes::share::create_share_token,
        routes::share::list_share_tokens,
        routes::share::revoke_share_token,
        routes::share::get_share_scope,
        routes::share::get_share_library_items,
        routes::share::get_share_item,
        routes::share::guest_stream,
        routes::share::get_guest_technical_info,
        routes::share::guest_hls_session,
        routes::share::guest_end_hls_session,
        routes::share::guest_serve_hls_file,
        routes::share::get_guest_show,
        routes::share::get_guest_season_items,
        routes::share::get_guest_item_image,
        routes::share::get_guest_show_image,
        routes::share::get_guest_season_image,
        routes::share::get_guest_subtitles,
        routes::share::get_guest_subtitle_track,
        routes::auth::login,
        routes::identity::pairing::start,
        routes::identity::pairing::approve,
        routes::identity::pairing::poll,
        routes::auth::logout,
        routes::auth::register,
        routes::auth::registration_status,
        routes::auth::setup_status,
        routes::auth::complete_setup,
        routes::auth::me,
        routes::auth::pin_override,
        routes::auth::oidc_login,
        routes::auth::oidc_callback,
        routes::me::update_profile,
        routes::me::set_theme,
        routes::me::change_password,
        routes::me::get_preferences,
        routes::me::set_preference,
        routes::me::reset_preference,
        routes::me::get_stats,
        routes::me::list_own_sessions,
        routes::me::list_own_sessions_page,
        routes::me::logout_everywhere,
        routes::me::revoke_own_session,
        routes::devices::list_own_devices,
        routes::devices::rename_own_device,
        routes::devices::revoke_own_device,
        routes::devices::merge_own_device,
        routes::devices::list_all_devices,
        routes::devices::revoke_device,
        routes::users::list_users,
        routes::users::create_user,
        routes::users::get_user,
        routes::users::update_user,
        routes::users::delete_user,
        routes::users::get_user_libraries,
        routes::users::set_user_libraries,
        routes::users::get_user_stats,
        routes::webhooks::test_webhook,
        routes::admin::list_active_sessions,
        routes::admin::get_duplicates,
        routes::admin::resolve_duplicates,
        routes::admin::get_resolved_duplicates,
        routes::admin::undo_duplicate_resolution,
        routes::admin::get_health,
        routes::admin::get_library_mounts,
        routes::admin::get_needs_review,
        routes::admin::get_metadata_providers,
        routes::admin::get_metadata_refresh_status,
        routes::admin::search_metadata,
        routes::admin::apply_metadata,
        routes::admin::search_show_metadata,
        routes::admin::apply_show_metadata,
        routes::admin::generate_trickplay,
        routes::share::purge_share_token,
        routes::backups::list_backups,
        routes::backups::create_backup,
        routes::backups::delete_backup,
        routes::backups::download_backup,
        routes::backups::restore_backup,
        routes::libraries::list_scan_schedules,
        routes::libraries::get_scan_schedule,
        routes::libraries::put_scan_schedule,
        routes::libraries::delete_scan_schedule,
        routes::downloads::request_download,
        routes::downloads::tickets::issue_original_ticket,
        routes::downloads::tickets::issue_prepared_ticket,
        routes::downloads::tickets::revoke_original_ticket,
        routes::downloads::tickets::revoke_prepared_ticket,
        routes::downloads::tickets::await_original_ticket,
        routes::downloads::tickets::await_prepared_ticket,
        routes::downloads::tickets::transfer_original,
        routes::downloads::tickets::transfer_prepared,
        routes::downloads::download_options,
        routes::downloads::serve_download,
        routes::downloads::delete_download,
        routes::downloads::list_downloads,
        routes::downloads::list_downloads_page,
        routes::downloads::list_admin_downloads,
        routes::downloads::list_admin_downloads_page,
        routes::downloads::delete_admin_download,
        routes::downloads::serve_original,
        routes::downloads::cancel_download,
        routes::downloads::retry_download,
        routes::jobs::list_jobs,
        routes::jobs::queue_summary,
        routes::jobs::get_job,
        routes::jobs::list_job_runs,
        routes::jobs::cancel_job,
        routes::jobs::retry_job,
        routes::items::delete_item,
        routes::sessions::list_sessions,
        routes::sessions::list_sessions_page,
        routes::sessions::revoke_all_sessions,
        routes::sessions::revoke_session,
        routes::scheduled_tasks::list_tasks,
        routes::scheduled_tasks::list_job_kinds,
        routes::scheduled_tasks::create_task,
        routes::scheduled_tasks::update_task,
        routes::scheduled_tasks::delete_task,
        routes::scheduled_tasks::run_task,
        routes::scheduled_tasks::list_runs,
        routes::system::get_system_info,
        routes::system::get_system_storage,
        routes::metrics::get_metrics,
        routes::settings::get_settings,
        routes::settings::update_setting,
        routes::settings::reset_setting,
        routes::settings::validate_provider_credential,
        routes::events::events,
        routes::activity_feed::list_activity,
        routes::party::create_party,
        routes::party::list_parties,
        routes::party::get_party,
        routes::party::join_party,
        routes::party::set_ready,
        routes::party::start_party,
        routes::party::control_party,
        routes::party::chat_party,
        routes::party::leave_party,
        routes::party::party_events,
        routes::webhooks::create_webhook,
        routes::webhooks::list_webhooks,
        routes::webhooks::delete_webhook,
        routes::theme::list_themes,
        routes::theme::theme_boot_script,
        routes::locale::locale_boot_script,
        routes::theme::import_theme,
        routes::theme::get_engine,
        routes::theme::set_engine,
        routes::theme::activate_theme,
        routes::theme::delete_theme,
    ),
    components(
        schemas(
            routes::dto::HealthResponse,
            routes::dto::ArtworkSize,
            routes::dto::ArtworkBytes,
            routes::browse::BrowseRequest,
            routes::browse::BrowseScopeRequest,
            routes::dto::LibraryResponse,
            routes::dto::DetectedFolderResponse,
            routes::dto::HomeResponse,
            routes::dto::HomeLibraryRowResponse,
            routes::dto::ScanAcceptedResponse,
            routes::libraries::CreateLibraryRequest,
            routes::libraries::UpdateLibraryRequest,
            routes::dto::GenreResponse,
            routes::dto::GenreSummary,
            routes::dto::CastSummary,
            routes::dto::CrewSummary,
            routes::dto::PersonResponse,
            routes::dto::ItemResponse,
            routes::dto::ItemSummaryResponse,
            routes::dto::PaginatedItemsResponse,
            routes::dto::PaginatedShowsResponse,
            routes::dto::SmartPlaylistResponse,
            routes::dto::CollectionResponse,
            routes::dto::ShowResponse,
            routes::dto::ShowSummaryResponse,
            routes::dto::SeasonResponse,
            routes::dto::ShowDetailResponse,
            routes::dto::ShowSummary,
            routes::dto::SeasonDetailResponse,
            routes::dto::ArtistResponse,
            routes::dto::AlbumResponse,
            routes::dto::ArtistSummary,
            routes::dto::ArtistDetailResponse,
            routes::dto::AlbumDetailResponse,
            routes::dto::TechnicalSummaryResponse,
            routes::dto::TechnicalInfoResponse,
            routes::dto::ProbeStateResponse,
            routes::dto::AudioTrackResponse,
            routes::dto::SubtitleTrackResponse,
            routes::dto::PlaybackStateResponse,
            routes::dto::PlaybackSyncResponse,
            routes::dto::PlaybackSyncOutcome,
            routes::playback::sync::PlaybackSyncRequest,
            routes::playback_grants::PlaybackGrantRequest,
            routes::playback_grants::PlaybackGrantMode,
            routes::dto::PlaybackGrantResponse,
            routes::dto::PlaybackRenewalResponse,
            routes::playback::sync::PlaybackSnapshotsRequest,
            routes::dto::PlaybackSnapshotItem,
            routes::dto::PlaybackSnapshotsResponse,
            routes::dto::OverrideResponse,
            routes::dto::ProviderMetadataResponse,
            routes::dto::MetadataDetailResponse,
            routes::dto::SubtitleResponse,
            routes::dto::SubtitleCandidateResponse,
            routes::dto::SubtitleDownloadRequest,
            routes::dto::TrickplayManifestResponse,
            routes::dto::TrickplayStatusResponse,
            routes::dto::TrickplayGenerateResponse,
            routes::admin::GenerateTrickplayRequest,
            routes::dto::UserResponse,
            routes::dto::ProfileResponse,
            routes::dto::PreferencesResponse,
            routes::dto::PreferenceValueResponse,
            routes::dto::PreferenceAppliedResponse,
            routes::dto::ChangePasswordResponse,
            routes::me::UpdateProfileRequest,
            routes::me::UpdateThemeRequest,
            routes::me::ChangePasswordRequest,
            routes::me::UpdatePreferenceRequest,
            routes::dto::ShareTokenResponse,
            routes::dto::GuestShareResponse,
            routes::smart_playlists::SmartPlaylistRequest,
            routes::collections::CollectionRequest,
            routes::collections::AddCollectionItemRequest,
            routes::overrides::ApplyOverrideRequest,
            routes::overrides::ClearOverrideRequest,
            routes::playback::PlaybackUpdateRequest,
            routes::share::CreateShareTokenRequest,
            routes::auth::LoginRequest,
            routes::auth::RegisterRequest,
            routes::auth::PinOverrideRequest,
            routes::dto::AuthResponse,
            routes::dto::DeviceStartResponse,
            routes::identity::pairing::DeviceDecision,
            routes::identity::pairing::DevicePoll,
            routes::dto::RegistrationStatus,
            routes::dto::SetupStatus,
            routes::users::CreateUserRequest,
            routes::users::UpdateUserRequest,
            routes::users::SetLibrariesRequest,
            routes::dto::HlsSessionResponse,
            routes::dto::DownloadResponse,
            routes::dto::DownloadTicketResponse,
            routes::dto::DownloadReadinessResponse,
            routes::dto::JobResponse,
            routes::dto::JobSummaryResponse,
            routes::dto::JobKindOptionResponse,
            routes::dto::JobProgressResponse,
            routes::dto::JobListResponse,
            routes::dto::JobRunResponse,
            routes::dto::DownloadOptionsResponse,
            routes::dto::DownloadTierResponse,
            routes::downloads::DownloadRequest,
            routes::dto::ActivityFeedEntryDto,
            routes::dto::ActivityFeedResponse,
            routes::dto::WebhookConfigResponse,
            routes::dto::WebhookConfigsResponse,
            routes::dto::SystemInfoResponse,
            routes::dto::SystemCountsResponse,
            routes::dto::OidcStatusResponse,
            routes::dto::StorageResponse,
            routes::dto::LibraryStorageResponse,
            routes::dto::CacheUsageResponse,
            routes::dto::DiskUsageResponse,
            routes::dto::SessionResponse,
            routes::dto::DeviceResponse,
            routes::devices::RenameDeviceRequest,
            routes::devices::MergeDeviceRequest,
            routes::dto::ScheduleSpecDto,
            routes::dto::ScheduledTaskResponse,
            routes::dto::ScheduledTaskRunResponse,
            routes::dto::MetadataRefreshProviderStatusResponse,
            routes::dto::MetadataRefreshStateResponse,
            routes::dto::MetadataRefreshStatusResponse,
            routes::dto::JobKindResponse,
            routes::dto::CreateScheduledTaskRequest,
            routes::dto::UpdateScheduledTaskRequest,
            routes::dto::AdminDownloadResponse,
            routes::dto::ActiveSessionsResponse,
            routes::dto::ActiveSessionResponse,
            routes::dto::ActiveSessionItemResponse,
            routes::dto::ActiveSessionScopeResponse,
            routes::dto::ActiveSessionPermitsResponse,
            routes::dto::ActiveSessionSourceResponse,
            routes::dto::ActiveSessionsCoverageResponse,
            routes::dto::SettingValueResponse,
            routes::dto::CredentialDispositionResponse,
            routes::dto::ReadOnlySettingResponse,
            routes::dto::SettingsResponse,
            routes::dto::SettingAppliedResponse,
            routes::dto::UpdateSettingRequest,
            routes::dto::ValidateProviderCredentialRequest,
            routes::dto::ProviderCredentialValidationResponse,
            routes::dto::DuplicateGroupResponse,
            routes::dto::DuplicateItemResponse,
            routes::dto::DuplicateResolutionResponse,
            routes::dto::DuplicateResolutionAction,
            routes::dto::ResolveDuplicatesRequest,
            routes::dto::UndoDuplicateResolutionRequest,
            routes::dto::HealthReportResponse,
            routes::dto::ScanCollisionResponse,
            routes::dto::ScanCollisionsResponse,
            routes::dto::EpisodeGapShowResponse,
            routes::dto::EpisodeGapsResponse,
            routes::dto::LibraryMountResponse,
            routes::dto::LibraryMountsResponse,
            routes::dto::HealthGroupResponse,
            routes::dto::HealthItemResponse,
            routes::dto::NeedsReviewPageResponse,
            routes::dto::NeedsReviewShowResponse,
            routes::dto::LibraryPipelineStatusResponse,
            routes::dto::BulkEnrichmentRequest,
            routes::dto::EnrichmentAcceptedResponse,
            routes::dto::EnrichmentPreviewRequest,
            routes::dto::EnrichmentPreviewRowResponse,
            routes::dto::PendingEnrichmentPageResponse,
            routes::dto::PendingEnrichmentRowResponse,
            routes::dto::EnrichmentModeDto,
            routes::dto::EnrichmentTargetKindDto,
            routes::dto::EnrichmentTargetRequest,
            routes::dto::EnrichmentFilterRequest,
            routes::dto::BackupResponse,
            routes::dto::RestoreAcceptedResponse,
            routes::dto::UserStatsResponse,
            routes::dto::AdminUserStatsResponse,
            routes::dto::LibraryStatResponse,
            routes::dto::TopTitleResponse,
            routes::dto::MonthlyStatResponse,
            routes::dto::WebhookTestResponse,
            routes::dto::ScanScheduleResponse,
            routes::dto::PartyDetailResponse,
            routes::dto::PartySummaryResponse,
            routes::party::CreatePartyRequest,
            routes::party::ReadyRequest,
            routes::party::ControlAction,
            routes::party::ChatRequest,
            routes::party::ChatKindDto,
            routes::dto::PartyChatMessageDto,
            routes::libraries::ScheduleRequest,
            routes::webhooks::CreateWebhookRequest,
            routes::dto::ThemeSummaryResponse,
            routes::dto::ThemeSourceResponse,
            routes::theme::ImportThemeRequest,
            routes::dto::ThemeEngineResponse,
            routes::dto::SetThemeEngineRequest,
            mariner_core::DomainEventName,
            mariner_core::PartyEventName,
            mariner_core::PresenceEventName,
            ErrorBody
        )
    ),
    tags(
        (name = "system", description = "System endpoints — health, metrics, version"),
        (name = "auth", description = "Authentication — login, logout, session management, OIDC"),
        (name = "me", description = "Self-service — the caller's own profile, preferences, password, stats, sessions, and devices"),
        (name = "sessions", description = "Session management — admin device list and revocation"),
        (name = "devices", description = "Client devices — admin device list and revocation"),
        (name = "settings", description = "Runtime settings — read, apply, and reset editable config"),
        (name = "theme", description = "Appearance themes — catalog, per-user selection, and the render-blocking boot payload"),
        (name = "locale", description = "Interface locale — render-blocking language boot payload"),
        (name = "users", description = "User management — admin-invite flow, profile, library grants, parental controls"),
        (name = "libraries", description = "Library browsing — list, detail, and paginated items"),
        (name = "browse", description = "Compound browsing — one query with multi-key sort and compound filters across every listing surface"),
        (name = "items", description = "Media item detail — single item with merged metadata"),
        (name = "home", description = "Home feed — one request with featured, continue-watching, favorites, and per-library recent additions"),
        (name = "search", description = "Local library search — title substring matching against scanned metadata"),
        (name = "genres", description = "Genre browsing — list, detail, and paginated items by genre"),
        (name = "people", description = "People browsing — list, detail, and paginated credits by person"),
        (name = "shows", description = "TV show/season browsing — shows, seasons, and episodes"),
        (name = "music", description = "Music browsing — artists, albums, and tracks"),
        (name = "streaming", description = "Media streaming — direct play with Range support, transcode, and HLS adaptive-bitrate"),
        (name = "subtitles", description = "Subtitle tracks — discovery, extraction, and WebVTT serving"),
        (name = "playback", description = "Playback resume state — positions, continue-watching, next-up"),
        (name = "party", description = "Watch-together party mode — server-authoritative rooms, lobby, and synced transport"),
        (name = "favorites", description = "Favorites/watchlist — the viewer's marked items"),
        (name = "collections", description = "Collections — curated, ordered item groups"),
        (name = "smart-playlists", description = "Smart playlists — rule-based saved queries evaluated at read time"),
        (name = "metadata", description = "Manual metadata overrides on top of provider values"),
        (name = "enrichment", description = "Metadata enrichment — single, bulk and async"),
        (name = "share-tokens", description = "Guest share token management — issue, list, and revoke time-limited share links"),
        (name = "share", description = "Guest access — token-scoped browse and stream via a share link"),
        (name = "downloads", description = "Offline downloads — request, serve, and manage cached download files"),
        (name = "jobs", description = "On-demand background jobs — inspect, cancel, and retry queued work"),
        (name = "events", description = "Real-time domain events — SSE stream and the persisted activity feed"),
        (name = "webhooks", description = "Admin-managed webhook destinations for domain events"),
        (name = "admin", description = "Admin diagnostics — duplicates, media health, and the active playback-session inspector"),
        (name = "backups", description = "Database backups — create, list, download, delete, restore"),
        (name = "scheduled-tasks", description = "Background scheduled tasks — list, edit, run, and inspect run history"),
    )
)]
pub struct ApiDoc;

/// Application state available to all request handlers via Axum's `State` extractor.
///
/// Holds one application service per business capability plus the
/// in-process domain-event bus. Handlers extract the single service they need
/// via `FromRef`.
#[derive(Clone)]
pub struct AppState {
    /// Database connection pool — available for handlers that need direct DB access.
    pub pool: SqlitePool,
    /// Passive liveness of the single-writer actor; readiness fails when false.
    pub write_health: mariner_core::WriteHealth,
    /// Cancelled when graceful shutdown starts; long-lived HTTP streams observe
    /// it and readiness reports not-ready.
    pub shutdown: tokio_util::sync::CancellationToken,
    /// External tool availability captured at startup (`ffmpeg`/`ffprobe`).
    /// Readiness reports this cached verdict instead of rescanning `PATH` on
    /// every probe; the binary fails fast at boot when a tool is missing.
    pub external_tools: Result<(), String>,
    /// Process-wide Prometheus registry. One instance per server: the HTTP
    /// middleware records into it and `GET /api/v1/metrics` encodes it.
    pub metrics: Arc<mariner_core::metrics::Metrics>,
    /// Item browsing: paginated listings with enrichment.
    pub browse_service: BrowseService,
    /// Technical info: an item's probed container/codec data plus lazy probe
    /// requests.
    pub technical_info_service: TechnicalInfoService,
    /// Per-library mount circuit breaker, shared by browse and the scan
    /// orchestrator. `None` in tests and compatibility shims.
    pub mount_health: Option<mariner_core::services::MountHealth>,
    /// Genre listing/detail.
    pub genre_service: GenreService,
    /// Library listing/detail.
    pub library_service: LibraryService,
    /// Person listing/detail.
    pub person_service: PersonService,
    /// Title search.
    pub search_service: SearchService,
    /// Smart playlists: rule-based saved queries evaluated at read time.
    pub smart_playlist_service: SmartPlaylistService,
    /// User-owned collections: curated, ordered item groups.
    pub collection_service: CollectionService,
    /// Watchlist: the viewer's marked items.
    pub favorite_service: FavoriteService,
    /// Home-feed composition: aggregates library/browse/playback/favorites
    /// into the single snapshot `GET /api/v1/home` serves.
    pub home_service: HomeService,
    /// Manual metadata overrides.
    pub override_service: OverrideService,
    /// TV show/season browsing.
    pub show_service: ShowService,
    /// Music artist/album browsing.
    pub music_service: MusicService,
    /// Playback resume state: positions, continue-watching, next-up.
    pub playback_service: PlaybackService,
    /// Authentication session management: login, logout, session validation.
    pub auth_service: AuthService,
    pairing: std::sync::Arc<mariner_core::services::identity::pairing::PairingService>,
    pairing_limits: std::sync::Arc<crate::middleware::RateLimiter>,
    /// User account management: CRUD, password hashing, library grants.
    pub installation_service: InstallationService,
    pub user_service: UserService,
    /// Viewer profiles: persona, avatar, and per-profile preferences.
    pub profile_service: ProfileService,
    /// Client devices: grouping sessions per browser/app installation.
    pub device_service: DeviceService,
    /// Guest sharing: admin-issued, time-limited share tokens scoped to one
    /// library or one item, plus guest scope resolution.
    pub share_service: ShareService,
    /// OIDC single sign-on. None when OIDC is not configured.
    pub oidc_service: Option<OidcService>,
    /// Direct-play streaming: item lookup, content-type, range parsing.
    pub stream_service: StreamService,
    pub playback_grants: mariner_core::services::playback_grants::PlaybackGrants,
    /// Software transcoding: capability decision, ffmpeg orchestration.
    pub transcode_service: TranscodeService,
    /// Subtitle discovery + extraction + WebVTT conversion.
    pub subtitle_service: SubtitleService,
    /// HLS adaptive-bitrate streaming: session orchestration, segment serving.
    pub hls_service: HlsService,
    /// Watch-together parties: in-memory rooms with a server-owned
    /// playback timeline. Shares its room registry with `hls_service` (the
    /// serving gate resolves party membership) and mints sessions on the SAME
    /// `hls_service` instance the routes serve from.
    pub party_service: PartyService,
    /// mkv→fMP4 remux (Direct Stream): the `-c copy` cache between direct play
    /// and transcode.
    pub remux_service: RemuxService,
    /// Read-only admin playback-session diagnostics over the live HLS session
    /// registry and the remux in-flight map. Rebuilt whenever either service
    /// is replaced ([`Self::with_hls`] / [`Self::with_remux`]).
    pub session_diagnostics_service: mariner_core::services::SessionDiagnosticsService,
    /// Offline download orchestration: transcode, cache, track, serve.
    pub download_service: DownloadService,
    /// On-demand background jobs: enqueue, dispatch, progress, cancel, retry.
    pub queue_service: QueueService,
    /// Webhook configuration + delivery.
    pub webhook_service: WebhookService,
    /// Activity-feed persistence + pruning.
    pub activity_feed_service: ActivityFeedService,
    /// Metadata enrichment. Optional — set via [`AppState::with_enrichment`].
    pub enrichment_service: Option<EnrichmentService>,
    /// Technical probing — ffprobe codec/bitrate/resolution data.
    /// Optional — set via [`AppState::with_probe`].
    pub probe_service: Option<ProbeService>,
    /// Scan pipeline orchestration: walk → probe → enrich → trickplay, the
    /// in-flight registry, and cancellation.
    ///
    /// Constructed in [`AppState::new`] with an empty event bus; the binary
    /// replaces it with the fully-populated bus after all subscribers are
    /// registered (the same wiring rule as enrichment).
    pub scan_orchestrator: ScanOrchestratorService,
    /// Trickplay thumbnail generation. Optional — set via
    /// [`AppState::with_trickplay`]. When set, enrichment also generates
    /// trickplay sprite sheets.
    pub trickplay_service: Option<TrickplayService>,
    /// Skip intro/credits markers. Optional — set via [`AppState::with_markers`]
    /// from config in the binary; routes 503 until then.
    pub markers_service: Option<MarkerService>,
    /// Marker analysis service. Optional — set via [`AppState::with_marker_analysis`]
    /// so the admin analyze endpoint can enqueue sweeps.
    pub marker_analysis: Option<mariner_core::services::MarkerAnalysisService>,
    /// Local artwork cache. Optional — set via [`AppState::with_images`]
    /// from config in the binary; routes 503 until then (test AppStates that
    /// don't exercise images are unaffected).
    pub image_service: Option<ImageService>,
    /// In-process domain-event bus. Subscribers are registered in
    /// [`AppState::new`] — today that is the logging subscriber; future
    /// subscribers (search index, websockets, …) register here too.
    pub events: EventBus,
    /// Broadcast channel carrying serialized [`EventEnvelope`]s for realtime
    /// clients — the envelope carries the name, audience, and payload so a
    /// transport never re-parses the JSON. The
    /// [`SseSubscriber`](mariner_core::event_subscribers::SseSubscriber)
    /// pushes domain events onto it; the party service pushes presence and
    /// room events; `GET /api/v1/events` fans out the viewer-visible subset.
    pub event_broadcast: tokio::sync::broadcast::Sender<mariner_core::events::EventEnvelope>,
    /// Bounds concurrent `GET /api/v1/events` subscribers globally and per
    /// account. Each stream holds one permit for its lifetime; at either cap
    /// the route returns `503` + `Retry-After` instead of opening another
    /// unbounded stream.
    pub sse_subscribers: Arc<SseLimits>,
    /// Externally-visible base URL of this server.
    ///
    /// When set, handlers should use this to construct absolute URLs
    /// (stream URLs, poster URLs, OIDC redirect URIs, …). When `None`
    /// the server falls back to connection-level information.
    pub public_url: Option<String>,
    /// Server introspection (identity, counters, storage). Constructed with
    /// defaults in [`AppState::new`]; the binary replaces it with the
    /// config-backed instance via [`AppState::with_system_service`].
    pub system_service: SystemService,
    /// Media-item detail (single-item enrichment, trailers/companies, episode
    /// artwork fallback) and deletion (DB teardown + cache collection).
    pub item_service: ItemService,
    /// Duplicate detection + durable resolution.
    pub duplicate_service: DuplicateService,
    /// Runtime config store (DB overrides + provenance).
    pub config_store: std::sync::Arc<ConfigStore>,
    /// Runtime settings management (read/apply/reset).
    pub settings_service: SettingsService,
    /// Appearance theme packages: built-in catalog, uploads, and the active
    /// selection. The boot payload and admin surface read through it.
    pub theme_service: ThemeService,
    /// Database backups (snapshot/list/delete/restore).
    pub backup_service: BackupService,
    /// Per-library scan scheduling.
    pub schedule_service: ScheduleService,
    /// Generic scheduled-task engine.
    pub scheduler_service: SchedulerService,
    /// Auth attempt rate limiter — bounds login/register/PIN-override per
    /// (client IP, account) key to blunt online brute force.
    pub auth_rate_limiter: std::sync::Arc<crate::middleware::RateLimiter>,
    /// Guest share-stream rate limiter — bounds how fast a share link can
    /// drive the transcode/remux machinery (a link is bearer access;
    /// forty-five-fc High mitigation). Keyed per token.
    pub guest_stream_rate_limiter: std::sync::Arc<crate::middleware::RateLimiter>,
    /// Provider credential-test rate limiter — bounds upstream validation
    /// calls per admin account.
    pub provider_validation_rate_limiter: std::sync::Arc<crate::middleware::RateLimiter>,
}

impl AppState {
    /// Build application state from a connection pool. Each service holds a
    /// pool clone — `SqlitePool` is cheap to clone (internally an Arc).
    ///
    /// `session_expiry_seconds` configures the auth session lifetime.
    /// Pass `None` to use the default (72 hours).
    ///
    /// Detects NVENC availability at startup (~1s) — the result is cached
    /// in `TranscodeService` for the lifetime of the server.
    pub fn new(pool: SqlitePool, session_expiry_seconds: Option<i64>) -> Self {
        let mut events = EventBus::new();
        events.subscribe(LoggingSubscriber);
        let (event_broadcast, _) =
            tokio::sync::broadcast::channel(mariner_core::event_subscribers::SSE_CHANNEL_CAPACITY);

        let expiry = session_expiry_seconds
            .unwrap_or(mariner_core::services::auth::DEFAULT_SESSION_EXPIRY_SECONDS);

        // Home-feed composition shares these instances with the routes; build locals.
        let browse_service = BrowseService::new(pool.clone());
        let item_service = ItemService::new(pool.clone());
        let technical_info_service = TechnicalInfoService::new(pool.clone());
        let library_service = LibraryService::new(pool.clone())
            .with_cache_cleaner(mariner_core::services::CacheCleaner::default_dirs());
        let playback_service = PlaybackService::new(pool.clone());
        let favorite_service = FavoriteService::new(pool.clone());
        let home_service = HomeService::new(
            pool.clone(),
            library_service.clone(),
            browse_service.clone(),
            item_service.clone(),
            playback_service.clone(),
            favorite_service.clone(),
        );

        let schedule_service = ScheduleService::new(pool.clone());
        // Empty scheduler — the binary registers the executors and replaces it.
        let scheduler_service = SchedulerService::new(pool.clone(), ExecutorRegistry::new());
        let queue_service =
            QueueService::new(pool.clone(), ExecutorRegistry::new()).with_events(events.clone());

        // One party registry is shared by the party service and the HLS serving
        // gate; the binary replaces both with config-backed instances.
        let hls_service = HlsService::new(std::path::PathBuf::from("./data/hls"), 3600, 1, 1);
        let party_registry = PartyRegistry::default();
        let party_service = PartyService::new(pool.clone(), party_registry.clone())
            .with_session_ops(hls_service.clone())
            // Presence events ride the viewer-scoped SSE stream; the binary re-wires
            // this to the live channel once its bus is populated.
            .with_presence_events(event_broadcast.clone());
        let hls_service = hls_service.with_party_registry(party_registry);
        // mkv→fMP4 remux (Direct Stream); the binary swaps in a config-backed instance.
        let remux_service = RemuxService::new(std::path::PathBuf::from("./data/remux"), 2, 604_800);
        let session_diagnostics_service = mariner_core::services::SessionDiagnosticsService::new(
            pool.clone(),
            hls_service.clone(),
            remux_service.clone(),
        );

        Self {
            pool: pool.clone(),
            write_health: mariner_core::WriteHealth::unhealthy(),
            shutdown: tokio_util::sync::CancellationToken::new(),
            // The binary's startup check is authoritative; tests start ready.
            external_tools: Ok(()),
            metrics: Arc::new(mariner_core::metrics::Metrics::new()),
            browse_service: browse_service.clone(),
            technical_info_service,
            mount_health: None,
            genre_service: GenreService::new(pool.clone()),
            library_service,
            person_service: PersonService::new(pool.clone()),
            search_service: SearchService::new(pool.clone()),
            smart_playlist_service: SmartPlaylistService::new(pool.clone())
                .with_browse(browse_service.clone()),
            collection_service: CollectionService::new(pool.clone())
                .with_browse(browse_service.clone()),
            favorite_service,
            home_service,
            override_service: OverrideService::new(pool.clone()),
            show_service: ShowService::new(pool.clone()),
            music_service: MusicService::new(pool.clone()),
            playback_service,
            auth_service: AuthService::with_expiry(pool.clone(), expiry),
            pairing: Default::default(),
            pairing_limits: std::sync::Arc::new(crate::middleware::RateLimiter::new(
                std::time::Duration::from_secs(60),
                10,
            )),
            installation_service: InstallationService::new(pool.clone(), None),
            user_service: UserService::new(pool.clone()),
            profile_service: ProfileService::new(pool.clone()),
            device_service: DeviceService::new(pool.clone()),
            share_service: ShareService::new(pool.clone()),
            stream_service: StreamService::new(pool.clone()),
            playback_grants: mariner_core::services::playback_grants::PlaybackGrants::new(
                StreamService::new(pool.clone()),
            ),
            transcode_service: TranscodeService::with_default_runner(),
            subtitle_service: SubtitleService::new(pool.clone()),
            hls_service,
            party_service,
            remux_service,
            session_diagnostics_service,
            download_service: DownloadService::new(
                pool.clone(),
                std::path::PathBuf::from("./data/downloads"),
                86400,
            )
            // The binary swaps in the config-backed instance; both carry the live bus.
            .with_events(events.clone()),
            webhook_service: WebhookService::new(pool.clone()),
            activity_feed_service: ActivityFeedService::new(pool.clone()),
            // Auth budget: 10 attempts per 15 min per key — fatal to a dictionary attack.
            auth_rate_limiter: std::sync::Arc::new(crate::middleware::RateLimiter::new(
                std::time::Duration::from_secs(900),
                10,
            )),
            // Guest stream budget: 120 req/min per token — a player needs only a handful.
            guest_stream_rate_limiter: std::sync::Arc::new(crate::middleware::RateLimiter::new(
                std::time::Duration::from_secs(60),
                120,
            )),
            // Provider credential checks: 10 per minute per admin — each makes an
            // upstream authenticated request.
            provider_validation_rate_limiter: std::sync::Arc::new(
                crate::middleware::RateLimiter::new(std::time::Duration::from_secs(60), 10),
            ),
            enrichment_service: None,
            probe_service: None,
            scan_orchestrator: ScanOrchestratorService::new(
                pool.clone(),
                mariner_core::scanner::ScannerService::with_event_bus(pool.clone(), events.clone()),
                events.clone(),
                None,
            ),
            trickplay_service: None,
            markers_service: None,
            marker_analysis: None,
            image_service: None,
            oidc_service: None,
            events,
            event_broadcast,
            sse_subscribers: Arc::new(SseLimits::new(
                MAX_SSE_SUBSCRIBERS,
                MAX_SSE_SUBSCRIBERS_PER_USER,
            )),
            public_url: None,
            system_service: SystemService::new(
                pool.clone(),
                "Mariner".to_owned(),
                StorageDirs::new(
                    std::path::PathBuf::from("./data"),
                    std::path::PathBuf::from("./data/downloads"),
                    std::path::PathBuf::from("./data/subtitles"),
                    std::path::PathBuf::from("./data/hls"),
                    std::path::PathBuf::from("./data/trickplay"),
                    std::path::PathBuf::from("./data/remux"),
                ),
                None,
                std::time::Instant::now(),
            ),
            item_service,
            duplicate_service: DuplicateService::new(pool.clone()),
            config_store: std::sync::Arc::new(ConfigStore::new(
                mariner_core::config::Config::default(),
                mariner_core::config::Config::default(),
                mariner_core::config::Config::default(),
                std::collections::HashMap::new(),
            )),
            settings_service: SettingsService::new(std::sync::Arc::new(ConfigStore::new(
                mariner_core::config::Config::default(),
                mariner_core::config::Config::default(),
                mariner_core::config::Config::default(),
                std::collections::HashMap::new(),
            ))),
            theme_service: ThemeService::new(pool.clone(), ThemeRegistry::builtin()),
            backup_service: BackupService::new(
                pool.clone(),
                std::path::PathBuf::from("./data/mariner.db"),
                std::path::PathBuf::from("./data/backups"),
                "Mariner".to_owned(),
            ),
            schedule_service,
            scheduler_service,
            queue_service,
        }
    }

    /// Attach the backup service — called from `main.rs` with the config-backed
    /// db path + backups dir.
    pub fn with_backup_service(mut self, service: BackupService) -> Self {
        self.backup_service = service;
        self
    }

    /// Attach the shared per-library mount circuit breaker — called from
    /// `main.rs`. Wires the same registry into library browsing (fail fast with
    /// 503 when a mount is offline) and the scan orchestrator (probe before a
    /// walk). The binary also attaches it to the orchestrator it builds.
    pub fn with_mount_health(mut self, mount_health: mariner_core::services::MountHealth) -> Self {
        self.browse_service = self
            .browse_service
            .clone()
            .with_mount_health(mount_health.clone());
        self.scan_orchestrator = self
            .scan_orchestrator
            .clone()
            .with_mount_health(mount_health.clone());
        self.mount_health = Some(mount_health);
        self
    }

    /// Attach the scan-schedule service.
    pub fn with_schedule_service(mut self, service: ScheduleService) -> Self {
        self.schedule_service = service;
        self
    }

    /// Attach the fully-wired scheduler engine — called from `main.rs` once the
    /// executors are registered.
    pub fn with_scheduler_service(mut self, service: SchedulerService) -> Self {
        self.scheduler_service = service;
        self
    }

    /// Replace the on-demand queue — called from `main.rs` so it shares the
    /// scheduler's executor registry, the event bus and the real config.
    pub fn with_queue_service(mut self, service: QueueService) -> Self {
        self.queue_service = service;
        self
    }

    /// Override the cached external-tool verdict (startup wiring and tests).
    pub fn with_external_tools(mut self, status: Result<(), String>) -> Self {
        self.external_tools = status;
        self
    }

    /// Replace the system service — called from `main.rs` so server name,
    /// cache directories, and OIDC status come from config.
    pub fn with_system_service(mut self, service: SystemService) -> Self {
        self.system_service = service;
        self
    }

    /// Rebuild the /home composer around the current capability-service
    /// instances, so a replaced service (item, library, browse, playback,
    /// favorite) leaves exactly one live clone in the composition.
    fn refreshed_home_service(&self) -> HomeService {
        HomeService::new(
            self.pool.clone(),
            self.library_service.clone(),
            self.browse_service.clone(),
            self.item_service.clone(),
            self.playback_service.clone(),
            self.favorite_service.clone(),
        )
    }

    /// Replace the item service — called from `main.rs` so cache directories
    /// come from config. The library service is NOT touched here: it owns its
    /// own cache cleaner, set once via [`Self::with_cleaners`] — so there is no
    /// cross-service delegation that can go stale.
    pub fn with_item_service(mut self, service: ItemService) -> Self {
        self.item_service = service;
        self.duplicate_service = self
            .duplicate_service
            .clone()
            .with_item_service(self.item_service.clone());
        // Re-point /home at the replaced item service so no stale clone lingers.
        self.home_service = self.refreshed_home_service();
        self
    }

    /// Set the shared server-owned cache cleaner on both the item and library
    /// services so a delete in either place removes the same per-item files.
    /// Configured once at startup — value data, no lockstep to keep in sync.
    pub fn with_cleaners(mut self, cleaner: mariner_core::services::CacheCleaner) -> Self {
        self.item_service = self.item_service.with_cache_cleaner(cleaner.clone());
        self.library_service = self.library_service.with_cache_cleaner(cleaner);
        self.duplicate_service = self
            .duplicate_service
            .clone()
            .with_item_service(self.item_service.clone());
        self.home_service = self.refreshed_home_service();
        self
    }

    /// Attach the runtime config store + settings service — called from
    /// `main.rs` after the DB overrides are loaded.
    pub fn with_config_management(
        mut self,
        config_store: std::sync::Arc<ConfigStore>,
        settings_service: SettingsService,
    ) -> Self {
        self.config_store = config_store;
        self.settings_service = settings_service;
        self
    }

    /// Replace the provider credential-test rate limiter (tests size it down).
    pub fn with_provider_validation_rate_limiter(
        mut self,
        limiter: std::sync::Arc<crate::middleware::RateLimiter>,
    ) -> Self {
        self.provider_validation_rate_limiter = limiter;
        self
    }

    /// Attach an enrichment service — called from `main.rs` after
    /// providers are constructed from config.
    pub fn with_enrichment(mut self, service: EnrichmentService) -> Self {
        self.enrichment_service = Some(service);
        self
    }

    /// Disable the webhook-delivery SSRF guard on the shared service —
    /// test-only (wiremock binds loopback; production never calls this).
    #[cfg(test)]
    pub fn with_ssrf_guard_disabled(mut self) -> Self {
        self.webhook_service = self
            .webhook_service
            .clone()
            .with_ssrf_guard_disabled_for_tests();
        self
    }

    /// Inject a WriteActor handle into all migrated services. Called from
    /// `main.rs` after `AppState` construction and in test helpers.
    pub fn with_write_actor_all(mut self, handle: &mariner_core::WriteActorHandle) -> Self {
        self.write_health = handle.health();
        let h = handle.clone();
        self.item_service = self.item_service.with_write_actor(h.clone());
        self.duplicate_service = self
            .duplicate_service
            .clone()
            .with_write_actor(h.clone())
            .with_item_service(self.item_service.clone());
        self.library_service = self.library_service.with_write_actor(h.clone());
        self.scan_orchestrator = self.scan_orchestrator.clone().with_write_actor(h.clone());
        self.webhook_service = self.webhook_service.with_write_actor(h.clone());
        self.installation_service = InstallationService::new(self.pool.clone(), Some(h.clone()));
        self.user_service = self.user_service.with_write_actor(h.clone());
        self.profile_service = self.profile_service.with_write_actor(h.clone());
        self.device_service = self.device_service.with_write_actor(h.clone());
        self.playback_service = self.playback_service.with_write_actor(h.clone());
        self.collection_service = self.collection_service.with_write_actor(h.clone());
        self.favorite_service = self.favorite_service.with_write_actor(h.clone());
        self.smart_playlist_service = self.smart_playlist_service.with_write_actor(h.clone());
        self.auth_service = self.auth_service.with_write_actor(h.clone());
        self.share_service = self.share_service.with_write_actor(h.clone());
        self.download_service = self.download_service.with_write_actor(h.clone());
        self.override_service = self.override_service.with_write_actor(h.clone());
        self.subtitle_service = self.subtitle_service.with_write_actor(h.clone());
        self.theme_service = self.theme_service.with_write_actor(h.clone());
        self
    }

    /// Attach the shutdown token that long-lived streams observe and readiness
    /// reports on.
    pub fn with_shutdown_token(mut self, token: tokio_util::sync::CancellationToken) -> Self {
        self.shutdown = token;
        self
    }

    /// Attach a probe service.
    pub fn with_probe(mut self, service: ProbeService) -> Self {
        self.probe_service = Some(service);
        self
    }

    /// Attach a trickplay service — called from `main.rs` after
    /// the runner is constructed from config.
    pub fn with_trickplay(mut self, service: TrickplayService) -> Self {
        self.trickplay_service = Some(service);
        self
    }

    /// Attach a marker service — called from `main.rs` after the service is
    /// constructed from config.
    pub fn with_markers(mut self, service: MarkerService) -> Self {
        self.markers_service = Some(service);
        self
    }

    /// Attach the marker analysis service — called from `main.rs` so the
    /// admin analyze endpoint can enqueue sweeps.
    pub fn with_marker_analysis(
        mut self,
        service: mariner_core::services::MarkerAnalysisService,
    ) -> Self {
        self.marker_analysis = Some(service);
        self
    }

    /// Replace the subtitle service — called from `main.rs` so the cache
    /// directory comes from `config.subtitles.cache_dir`. Tests call
    /// `AppState::new` and, when needed, replace it with a stubbed service.
    pub fn with_subtitles(mut self, service: SubtitleService) -> Self {
        self.subtitle_service = service;
        self
    }

    /// Replace the HLS service — called from `main.rs` so the cache
    /// directory comes from `config.hls.cache_dir` and NVENC availability
    /// can be threaded through.
    ///
    /// Party wiring is rebuilt alongside: a fresh shared registry
    /// goes to the new HLS instance (serving-gate membership) AND the party
    /// service, whose session ops wrap this same instance. Called once at
    /// startup, before any party can exist, so replacing the registry is safe.
    pub fn with_hls(mut self, service: HlsService) -> Self {
        let registry = PartyRegistry::default();
        let service = service.with_party_registry(registry.clone());
        self.party_service = PartyService::new(self.pool.clone(), registry)
            .with_session_ops(service.clone())
            // Presence events go out on the same broadcast channel `/api/v1/events`
            // fans out; the binary re-points this at the live channel afterwards.
            .with_presence_events(self.event_broadcast.clone());
        self.hls_service = service;
        self.rebuild_session_diagnostics();
        self
    }

    /// Replace the remux service — called from `main.rs` so the cache dir,
    /// concurrency, and TTL come from config.
    pub fn with_remux(mut self, service: RemuxService) -> Self {
        self.remux_service = service;
        self.rebuild_session_diagnostics();
        self
    }

    /// Re-point the admin session-diagnostics view at the current HLS/remux
    /// services — every replacement path goes through one place, so the view
    /// can never report a stale registry.
    fn rebuild_session_diagnostics(&mut self) {
        self.session_diagnostics_service = mariner_core::services::SessionDiagnosticsService::new(
            self.pool.clone(),
            self.hls_service.clone(),
            self.remux_service.clone(),
        );
    }

    /// Replace the download service — called from `main.rs` so the cache
    /// directory comes from `config.downloads.cache_dir`.
    pub fn with_downloads(mut self, service: DownloadService) -> Self {
        self.download_service = service;
        self
    }

    /// Attach the local artwork cache service — called from `main.rs`
    /// with the `[images]` config. Routes 503 until attached.
    pub fn with_images(mut self, service: ImageService) -> Self {
        self.image_service = Some(service);
        self
    }

    /// Upgrade the transcode service to use hardware encoding for the given
    /// mechanism when it passed its startup probe. `None` keeps software.
    /// Takes the already-resolved probe result so the hardware check runs
    /// only once at startup. The hardware runner is a plain ffmpeg runner —
    /// the encoder name and device flags are resolved from the mechanism per
    /// transcode, so this slot is mechanism-agnostic (NVENC, VAAPI, …).
    pub fn with_hardware_if(self, mechanism: Option<Mechanism>, device: u32) -> Self {
        if let Some(mech) = mechanism {
            Self {
                transcode_service: TranscodeService::with_hardware(
                    Arc::new(mariner_core::FfmpegRunner::new()),
                    Arc::new(mariner_core::FfmpegRunner::new()),
                    mech,
                    device,
                ),
                ..self
            }
        } else {
            self
        }
    }

    /// Attach an OIDC service — called from main.rs after the
    /// provider is discovered.
    pub fn with_oidc(mut self, service: OidcService) -> Self {
        self.oidc_service = Some(service);
        self
    }

    /// Set the public URL.
    pub fn with_public_url(mut self, url: Option<String>) -> Self {
        self.public_url = url;
        self
    }
}

/// Allow handlers to extract each service directly from `AppState`.
impl axum::extract::FromRef<AppState> for ThemeService {
    fn from_ref(state: &AppState) -> Self {
        state.theme_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for mariner_core::services::SessionDiagnosticsService {
    fn from_ref(state: &AppState) -> Self {
        state.session_diagnostics_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for BrowseService {
    fn from_ref(state: &AppState) -> Self {
        state.browse_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for TechnicalInfoService {
    fn from_ref(state: &AppState) -> Self {
        state.technical_info_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for GenreService {
    fn from_ref(state: &AppState) -> Self {
        state.genre_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for LibraryService {
    fn from_ref(state: &AppState) -> Self {
        state.library_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for PersonService {
    fn from_ref(state: &AppState) -> Self {
        state.person_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for SearchService {
    fn from_ref(state: &AppState) -> Self {
        state.search_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for SmartPlaylistService {
    fn from_ref(state: &AppState) -> Self {
        state.smart_playlist_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for CollectionService {
    fn from_ref(state: &AppState) -> Self {
        state.collection_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for FavoriteService {
    fn from_ref(state: &AppState) -> Self {
        state.favorite_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for OverrideService {
    fn from_ref(state: &AppState) -> Self {
        state.override_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for ShowService {
    fn from_ref(state: &AppState) -> Self {
        state.show_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for MusicService {
    fn from_ref(state: &AppState) -> Self {
        state.music_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for PlaybackService {
    fn from_ref(state: &AppState) -> Self {
        state.playback_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for AuthService {
    fn from_ref(state: &AppState) -> Self {
        state.auth_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for UserService {
    fn from_ref(state: &AppState) -> Self {
        state.user_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for DeviceService {
    fn from_ref(state: &AppState) -> Self {
        state.device_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for ShareService {
    fn from_ref(state: &AppState) -> Self {
        state.share_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for SqlitePool {
    fn from_ref(state: &AppState) -> Self {
        state.pool.clone()
    }
}

impl axum::extract::FromRef<AppState> for StreamService {
    fn from_ref(state: &AppState) -> Self {
        state.stream_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for Option<EnrichmentService> {
    fn from_ref(state: &AppState) -> Self {
        state.enrichment_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for Option<ProbeService> {
    fn from_ref(state: &AppState) -> Self {
        state.probe_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for ScanOrchestratorService {
    fn from_ref(state: &AppState) -> Self {
        state.scan_orchestrator.clone()
    }
}

impl axum::extract::FromRef<AppState> for Option<OidcService> {
    fn from_ref(state: &AppState) -> Self {
        state.oidc_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for Option<TrickplayService> {
    fn from_ref(state: &AppState) -> Self {
        state.trickplay_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for Option<MarkerService> {
    fn from_ref(state: &AppState) -> Self {
        state.markers_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for Option<mariner_core::services::MarkerAnalysisService> {
    fn from_ref(state: &AppState) -> Self {
        state.marker_analysis.clone()
    }
}

impl axum::extract::FromRef<AppState> for Option<ImageService> {
    fn from_ref(state: &AppState) -> Self {
        state.image_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for TranscodeService {
    fn from_ref(state: &AppState) -> Self {
        state.transcode_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for SubtitleService {
    fn from_ref(state: &AppState) -> Self {
        state.subtitle_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for HlsService {
    fn from_ref(state: &AppState) -> Self {
        state.hls_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for PartyService {
    fn from_ref(state: &AppState) -> Self {
        state.party_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for RemuxService {
    fn from_ref(state: &AppState) -> Self {
        state.remux_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for DownloadService {
    fn from_ref(state: &AppState) -> Self {
        state.download_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for WebhookService {
    fn from_ref(state: &AppState) -> Self {
        state.webhook_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for SystemService {
    fn from_ref(state: &AppState) -> Self {
        state.system_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for ItemService {
    fn from_ref(state: &AppState) -> Self {
        state.item_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for DuplicateService {
    fn from_ref(state: &AppState) -> Self {
        state.duplicate_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for SettingsService {
    fn from_ref(state: &AppState) -> Self {
        state.settings_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for std::sync::Arc<ConfigStore> {
    fn from_ref(state: &AppState) -> Self {
        state.config_store.clone()
    }
}

impl axum::extract::FromRef<AppState> for BackupService {
    fn from_ref(state: &AppState) -> Self {
        state.backup_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for ScheduleService {
    fn from_ref(state: &AppState) -> Self {
        state.schedule_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for SchedulerService {
    fn from_ref(state: &AppState) -> Self {
        state.scheduler_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for QueueService {
    fn from_ref(state: &AppState) -> Self {
        state.queue_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for ActivityFeedService {
    fn from_ref(state: &AppState) -> Self {
        state.activity_feed_service.clone()
    }
}

impl axum::extract::FromRef<AppState> for EventBus {
    fn from_ref(state: &AppState) -> Self {
        state.events.clone()
    }
}

/// Serialize the compile-time OpenAPI spec to pretty JSON.
///
/// Used by the binary's `--dump-openapi` flag — keeps utoipa knowledge
/// inside the api crate.
pub fn openapi_json() -> Result<String, serde_json::Error> {
    // Pretty-printed because `bin/gen-openapi.sh` writes it straight into the
    // committed openapi/spec.json, a reviewed diff; minified would be unreviewable.
    serde_json::to_string_pretty(&ApiDoc::openapi())
}

/// Directory (relative to the process working directory) containing the built
/// SPA. Served at `/` with an index.html fallback. Fixed convention —
/// deliberately not configurable.
pub const SPA_STATIC_DIR: &str = "web/dist";

/// Replace the credential-bearing segments of request paths before they are
/// logged: `/share/{token}/...`, `/share-tokens/{token}`, and
/// `/hls/{session_id}/...` carry secrets in the URL. The segment is replaced
/// with a constant marker — enough to correlate requests, never the secret
/// itself.
pub fn redact_sensitive_path(path: &str) -> String {
    let mut segments = path.split('/').collect::<Vec<_>>();
    for i in 1..segments.len() {
        match segments[i - 1] {
            "share" | "share-tokens" | "hls" => segments[i] = "***",
            _ => {}
        }
    }
    segments.join("/")
}

/// Build the full Axum router for the Mariner API.
///
/// `trusted_proxies` is the list of reverse-proxy IPs whose
/// `X-Forwarded-*` headers are honoured.
///
/// Middleware order matters: the request id is assigned first so it lands in
/// the trace span, then tracing, request-id propagation, and CORS. 5xx
/// responses also fire `on_failure`, so the info completion line is skipped to
/// avoid double-logging.
pub fn create_router(state: AppState, trusted_proxies: Vec<IpAddr>) -> Router {
    // Info-level span (the default TraceLayer spans are debug-level and invisible
    // at `log_level = "info"`); the request id comes from the outer layer.
    let trace = TraceLayer::new_for_http()
        .make_span_with(|request: &Request<Body>| {
            let request_id = request
                .extensions()
                .get::<RequestId>()
                .map(|id| id.header_value().to_str().unwrap_or("?").to_owned())
                .unwrap_or_else(|| "-".to_owned());
            // Share tokens and HLS session ids are credentials in URL paths — redact them.
            let path = redact_sensitive_path(request.uri().path());
            let span = info_span!(
                "http_request",
                request_id = %request_id,
                method = %request.method().as_str(),
                path = %path,
                // Declared unconditionally so the span shape is stable; without the
                // `telemetry` feature they stay `Empty` and are never recorded.
                otel.name = tracing::field::Empty,
                otel.kind = tracing::field::Empty,
                trace_id = tracing::field::Empty,
                span_id = tracing::field::Empty,
            );
            #[cfg(feature = "telemetry")]
            {
                let route = request
                    .extensions()
                    .get::<axum::extract::MatchedPath>()
                    .map(|matched| matched.as_str());
                crate::middleware::telemetry::enrich_request_span(
                    &span,
                    request.headers(),
                    request.method(),
                    route,
                );
            }
            span
        })
        .on_response(
            |response: &Response<Body>, latency: Duration, span: &Span| {
                let status = response.status();
                #[cfg(feature = "telemetry")]
                crate::middleware::telemetry::record_response_status(span, status);
                // 5xx also fire `on_failure`; skip the info line to avoid double-logging.
                if status.is_server_error() {
                    return;
                }
                // 4xx are the caller's fault but still worth WARN so operators see them.
                if status.is_client_error() {
                    tracing::warn!(
                        parent: span,
                        status = status.as_u16(),
                        latency_ms = latency.as_millis() as u64,
                        "request completed"
                    );
                    return;
                }
                tracing::info!(
                    parent: span,
                    status = status.as_u16(),
                    latency_ms = latency.as_millis() as u64,
                    "request completed"
                );
            },
        )
        .on_failure(
            |error: ServerErrorsFailureClass, latency: Duration, span: &Span| {
                tracing::warn!(
                    parent: span,
                    error = %error,
                    latency_ms = latency.as_millis() as u64,
                    "request failed"
                );
            },
        );

    // Capture the registry for the RED middleware; it runs after path matching.
    let metrics = state.metrics.clone();

    let middleware = ServiceBuilder::new()
        // Forwarded headers from trusted proxies — inner, so it runs before tracing.
        .layer(ForwardedHeadersLayer::new(trusted_proxies))
        .set_x_request_id(MakeRequestUuid)
        .layer(trace)
        .propagate_x_request_id()
        // Security headers on every response. Scripts are same-origin only (the
        // Scalar bundle is vendored and the docs page loads the spec via URL).
        // `style-src 'unsafe-inline'` remains required for theme-package CSS
        // injected at runtime and component-owned style variables; `img-src https:`
        // allows hotlinked artwork, and HSTS comes from the proxy.
        .layer(
            tower_http::set_header::SetResponseHeaderLayer::overriding(
                axum::http::header::X_CONTENT_TYPE_OPTIONS,
                axum::http::HeaderValue::from_static("nosniff"),
            ),
        )
        .layer(
            tower_http::set_header::SetResponseHeaderLayer::overriding(
                axum::http::header::X_FRAME_OPTIONS,
                axum::http::HeaderValue::from_static("DENY"),
            ),
        )
        .layer(
            tower_http::set_header::SetResponseHeaderLayer::overriding(
                axum::http::header::REFERRER_POLICY,
                axum::http::HeaderValue::from_static("no-referrer"),
            ),
        )
        .layer(
            tower_http::set_header::SetResponseHeaderLayer::overriding(
                axum::http::header::CONTENT_SECURITY_POLICY,
                axum::http::HeaderValue::from_static(
                    "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' https: data:; font-src 'self' data:; media-src 'self' blob:; connect-src 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'",
                ),
            ),
        )
        .layer(axum::middleware::from_fn(routes::playback_grants::cors))
        .layer(axum::middleware::from_fn(
            move |request: Request<Body>, next: axum::middleware::Next| {
                let metrics = metrics.clone();
                async move { crate::middleware::metrics::record(metrics, request, next).await }
            },
        ));

    // Serve the built web UI at `/` with an index.html fallback so client-side
    // routes (e.g. `/login`) survive a refresh; the API wildcard runs first, so
    // unmatched `/api/*` gets a JSON 404. `web/dist` is fixed, not configurable.
    Router::new()
        .merge(Scalar::with_url("/api/v1/docs", ApiDoc::openapi()).custom_html(SCALAR_DOCS_HTML))
        // The vendored bundle the docs page loads — same-origin, so the CSP allows it.
        .route(
            "/api/v1/docs/scalar.js",
            axum::routing::get(|| async {
                (
                    [(
                        axum::http::header::CONTENT_TYPE,
                        axum::http::HeaderValue::from_static(
                            "application/javascript; charset=utf-8",
                        ),
                    )],
                    SCALAR_STANDALONE_JS,
                )
            }),
        )
        // Resource sub-routers register full `/api/v1/...` paths, so routes merge
        // rather than nest — nesting would double the prefix.
        .merge(routes::router_with_shutdown(state.shutdown.clone()))
        // Unmatched API paths must return the JSON error shape, not the SPA fallback.
        .route("/api/*path", axum::routing::any(api_not_found))
        .fallback_service(spa_service(Path::new(SPA_STATIC_DIR)))
        .layer(middleware)
        // `DefaultBodyLimit` bounds every body-consuming extractor without its own
        // limit, so an oversized body is rejected with 413 while still arriving.
        .layer(axum::extract::DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES))
        .with_state(state)
}

/// Build the SPA static-serving service: serve files from `static_dir`,
/// falling back to `index.html` so client-side routes work on refresh. A
/// separate fn so tests can exercise it against a temp directory.
fn spa_service(static_dir: &Path) -> ServeDir<ServeFile> {
    ServeDir::new(static_dir).fallback(ServeFile::new(static_dir.join("index.html")))
}

/// JSON 404 for unmatched `/api/*` paths. Kept out of the OpenAPI spec — it
/// is a catch-all, not a documented endpoint.
async fn api_not_found() -> (StatusCode, Json<ErrorBody>) {
    (
        StatusCode::NOT_FOUND,
        Json(ErrorBody {
            code: "not_found".into(),
            message: "endpoint not found".into(),
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::util::ServiceExt;

    async fn test_state() -> AppState {
        // The binary crate owns the real pool; API-crate tests use a placeholder that
        // fails on real queries, so route tests needing one live in the binary crate.
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        let pool = SqlitePoolOptions::new()
            .connect_with(SqliteConnectOptions::new().filename(":memory:"))
            .await
            .expect("in-memory pool creation");
        AppState::new(pool, None)
    }

    async fn body_text(response: axum::response::Response) -> String {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn app_state_registers_logging_subscriber_on_bus() {
        let state = test_state().await;

        assert_eq!(
            state.events.subscriber_count(),
            1,
            "AppState::new must register the logging subscriber"
        );
    }

    /// Prove that content endpoints reject requests without a session.
    #[tokio::test]
    async fn content_endpoints_reject_unauthenticated_requests() {
        let (state, _token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = create_router(state, Vec::new());

        let endpoints: &[(&str, &str)] = &[
            ("GET", "/api/v1/libraries"),
            ("GET", "/api/v1/items/1"),
            ("GET", "/api/v1/home"),
            ("GET", "/api/v1/genres"),
            ("GET", "/api/v1/search?q=test"),
            ("GET", "/api/v1/continue-watching"),
            ("GET", "/api/v1/users"),
            ("POST", "/api/v1/auth/logout"),
        ];

        for &(method, uri) in endpoints {
            let req = Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .unwrap();
            let res = app.clone().oneshot(req).await.unwrap();
            assert_eq!(
                res.status(),
                StatusCode::UNAUTHORIZED,
                "{method} {uri} should reject unauthenticated requests"
            );
        }
    }

    #[tokio::test]
    async fn health_route_returns_200() {
        let app = create_router(test_state().await, Vec::new());

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let text = body_text(res).await;
        assert!(text.contains("ok"));
    }

    /// A request body over [`MAX_REQUEST_BODY_BYTES`] must be refused with
    /// 413 by the extractor — never buffered and handed to the handler.
    #[tokio::test]
    async fn over_limit_request_body_is_rejected_with_413() {
        let app = create_router(test_state().await, Vec::new());

        let oversized = vec![b' '; MAX_REQUEST_BODY_BYTES + 1];
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(oversized))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(
            res.status(),
            StatusCode::PAYLOAD_TOO_LARGE,
            "an over-limit request body must be rejected with 413"
        );
        // The rejection is a short extractor error, not an echo of the body.
        let text = body_text(res).await;
        assert!(
            text.len() < 1024,
            "rejection body must be small, got {} bytes",
            text.len()
        );
    }

    #[tokio::test]
    async fn openapi_json_is_reachable() {
        let app = create_router(test_state().await, Vec::new());

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/openapi.json")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);

        let text = body_text(res).await;
        let spec: serde_json::Value =
            serde_json::from_str(&text).expect("OpenAPI spec must be valid JSON");

        assert_eq!(spec["openapi"], "3.1.0");
        let paths = spec["paths"].as_object().expect("paths must be an object");
        let health_path = paths
            .keys()
            .find(|k| *k == "/api/v1/health")
            .expect("spec should contain the /api/v1/health path");
        assert_eq!(
            health_path, "/api/v1/health",
            "OpenAPI health endpoint path mismatch"
        );

        // utoipa only emits operations listed in `paths(...)`; an omission drops it.
        for expected in [
            "/api/v1/items/{id}/subtitles",
            "/api/v1/items/{id}/subtitles/{track_id}",
            "/api/v1/auth/login",
            "/api/v1/auth/logout",
            "/api/v1/auth/register",
            "/api/v1/auth/me",
            "/api/v1/auth/pin-override",
            "/api/v1/auth/oidc/login",
            "/api/v1/auth/oidc/callback",
            "/api/v1/users",
            "/api/v1/users/{id}",
            "/api/v1/users/{id}/libraries",
            "/api/v1/items/{id}/stream",
            "/api/v1/items/{id}/hls",
            "/api/v1/hls/{session_id}",
            "/api/v1/hls/{session_id}/{path}",
            "/api/v1/items/{id}/download",
            "/api/v1/downloads/{id}/file",
            "/api/v1/downloads/{id}",
            "/api/v1/downloads",
        ] {
            assert!(
                paths.contains_key(expected),
                "spec must document {expected} — add it to ApiDoc's paths(...) if missing"
            );
        }

        let tags = spec["tags"]
            .as_array()
            .expect("spec must have a tags array");
        let tag_names: Vec<&str> = tags.iter().filter_map(|t| t["name"].as_str()).collect();
        for expected_tag in ["auth", "users", "streaming", "downloads"] {
            assert!(
                tag_names.contains(&expected_tag),
                "spec must contain tag '{expected_tag}' — add it to ApiDoc's tags(...) if missing"
            );
        }

        let login_path = &paths["/api/v1/auth/login"];
        let login_responses = &login_path["post"]["responses"];
        assert!(
            login_responses.get("401").is_some(),
            "POST /api/v1/auth/login must document a 401 response"
        );

        let schemes = &spec["components"]["securitySchemes"];
        assert_eq!(schemes["bearerAuth"]["type"], "http");
        assert_eq!(schemes["bearerAuth"]["scheme"], "bearer");
        assert_eq!(schemes["cookieAuth"]["type"], "apiKey");
        assert_eq!(schemes["cookieAuth"]["in"], "cookie");
        assert_eq!(schemes["cookieAuth"]["name"], "mariner_session");

        let global_security = spec["security"]
            .as_array()
            .expect("spec must declare global security");
        assert!(
            global_security
                .iter()
                .any(|requirement| requirement.get("bearerAuth").is_some()),
            "global security must accept bearerAuth"
        );
        assert!(
            global_security
                .iter()
                .any(|requirement| requirement.get("cookieAuth").is_some()),
            "global security must accept cookieAuth"
        );
        assert!(
            !global_security
                .iter()
                .any(|requirement| requirement.as_object().is_some_and(|o| o.is_empty())),
            "global security must require a credential; public routes opt out"
        );

        let description = spec["info"]["description"]
            .as_str()
            .expect("spec must document the token lifecycle in info.description");
        for needle in [
            "Authorization: Bearer",
            "mariner_session",
            "session_expiry_hours",
            "revoked",
            "401",
        ] {
            assert!(
                description.contains(needle),
                "OpenAPI description must document '{needle}'"
            );
        }
        let token_description =
            spec["components"]["schemas"]["AuthResponse"]["properties"]["token"]["description"]
                .as_str()
                .expect("AuthResponse.token must carry a description");
        assert!(
            token_description.contains("Bearer"),
            "AuthResponse.token description must mention Bearer usage"
        );

        let allows_anonymous = |operation: &serde_json::Value| match operation.get("security") {
            Some(serde_json::Value::Array(requirements)) => {
                requirements.is_empty()
                    || requirements
                        .iter()
                        .any(|requirement| requirement.as_object().is_some_and(|o| o.is_empty()))
            }
            _ => false,
        };
        for (path, method) in [
            ("/api/v1/health", "get"),
            ("/api/v1/auth/login", "post"),
            ("/api/v1/auth/device/start", "post"),
            ("/api/v1/auth/device/poll", "post"),
            ("/api/v1/auth/register", "post"),
            ("/api/v1/auth/registration-status", "get"),
            ("/api/v1/auth/oidc/login", "get"),
            ("/api/v1/auth/oidc/callback", "get"),
            ("/api/v1/share/{token}", "get"),
            ("/api/v1/theme/boot.js", "get"),
            ("/api/v1/locale/boot.js", "get"),
        ] {
            assert!(
                allows_anonymous(&paths[path][method]),
                "{method} {path} must explicitly allow anonymous access in OpenAPI"
            );
        }
        assert!(
            !allows_anonymous(&paths["/api/v1/auth/device/approve"]["post"]),
            "device decisions must require an authenticated account"
        );
        assert!(
            !allows_anonymous(&paths["/api/v1/auth/me"]["get"]),
            "GET /api/v1/auth/me must keep the global auth requirement"
        );

        // The 500 response must reference a schema that actually exists.
        let health_path_item = &paths[health_path];
        let health_responses = &health_path_item["get"]["responses"];
        let resp_500 = health_responses
            .get("500")
            .expect("health endpoint should have a 500 response documented");
        let ref_path = resp_500["content"]["application/json"]["schema"]["$ref"]
            .as_str()
            .expect("500 response should have a $ref");
        let resolved = ref_path
            .strip_prefix("#/components/schemas/")
            .expect("$ref should point to a component schema");
        assert!(
            spec["components"]["schemas"]
                .as_object()
                .unwrap()
                .contains_key(resolved),
            "$ref '{resolved}' must have a matching entry in components/schemas"
        );
    }

    #[tokio::test]
    async fn scalar_ui_is_reachable() {
        let app = create_router(test_state().await, Vec::new());

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/docs")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let csp = res
            .headers()
            .get("content-security-policy")
            .and_then(|value| value.to_str().ok())
            .expect("CSP header present");
        assert!(
            csp.contains("script-src 'self'") && !csp.contains("script-src 'self' 'unsafe-inline'"),
            "scripts must be same-origin only, got CSP: {csp}"
        );
        let text = body_text(res).await;
        assert!(
            text.contains("scalar"),
            "response should contain Scalar UI HTML"
        );
        assert!(
            text.contains("data-url=\"/api/v1/openapi.json\""),
            "docs page must load the OpenAPI spec by URL, not inline"
        );
    }

    /// Unmatched /api/* paths must return the standard JSON 404 shape — never
    /// the SPA fallback (which would mask API errors as 200 HTML).
    #[tokio::test]
    async fn unmatched_api_paths_return_json_404() {
        let app = create_router(test_state().await, Vec::new());

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/does-not-exist")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let text = body_text(res).await;
        assert!(
            text.contains("not_found"),
            "API 404 must use the standard error shape, got: {text}"
        );
        assert!(
            text.contains("endpoint not found"),
            "API 404 must carry a human-readable message, got: {text}"
        );
    }

    #[test]
    fn sse_limits_enforce_global_and_per_user_caps() {
        let limits = SseLimits::new(2, 1);
        let alice = mariner_core::UserId::new();
        let bob = mariner_core::UserId::new();

        let alice_first = limits.try_acquire(&alice).expect("alice's first slot");
        assert!(
            limits.try_acquire(&alice).is_none(),
            "the per-user cap must reject a second stream for the same account"
        );

        let bob_first = limits.try_acquire(&bob).expect("bob's slot");
        let other = mariner_core::UserId::new();
        assert!(
            limits.try_acquire(&other).is_none(),
            "the global cap must reject an unrelated account"
        );

        drop(alice_first);
        assert!(
            limits.try_acquire(&other).is_some(),
            "releasing alice's slot must free global capacity"
        );
        drop(bob_first);
    }

    /// The SPA fallback serves index.html for client-side routes so deep links
    /// (e.g. /login) work on refresh.
    #[tokio::test]
    async fn spa_fallback_serves_index_html_for_client_routes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), "<html>mariner-spa</html>").unwrap();

        let app = Router::new().fallback_service(spa_service(dir.path()));

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/login")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let text = body_text(res).await;
        assert!(
            text.contains("mariner-spa"),
            "SPA fallback should serve index.html for client routes, got: {text}"
        );
    }
}
