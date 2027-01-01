use super::*;

use mariner_core::ShareToken;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub(crate) struct AuthResponse {
    user: UserResponse,
    /// Opaque session token for `Authorization: Bearer <token>`. Login and
    /// registration also set a session cookie. Device polling sets no cookies.
    token: String,
}

impl AuthResponse {
    pub(crate) fn new(
        user: &mariner_core::User,
        profile: &mariner_core::Profile,
        token: &str,
    ) -> Self {
        Self {
            user: UserResponse::from_user_and_profile(user, profile),
            token: token.to_owned(),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct DeviceStartResponse {
    /// Private polling credential. Never display, log or include in a URL.
    device_code: String,
    /// Display separately from the QR, e.g. ABCD-2345.
    user_code: String,
    /// Append this path to the configured server origin for the address-only QR.
    verification_uri: String,
    /// Lifetime in seconds, including the time after approval.
    expires_in: u64,
    /// Minimum polling interval in seconds.
    interval: u64,
}

impl From<mariner_core::services::identity::pairing::Codes> for DeviceStartResponse {
    fn from(codes: mariner_core::services::identity::pairing::Codes) -> Self {
        use mariner_core::services::identity::pairing::{INTERVAL, LIFETIME};
        Self {
            device_code: codes.device_code.into_string(),
            user_code: codes.user_code.into_string(),
            verification_uri: "/connect".into(),
            expires_in: LIFETIME.as_secs(),
            interval: INTERVAL.as_secs(),
        }
    }
}
/// A viewer profile as exposed via the API.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ProfileResponse {
    pub id: String,
    pub display_name: String,
    /// "standard" | "kid" | "grandparent".
    pub kind: String,
    /// Built-in avatar key; null renders initials.
    pub avatar_key: Option<String>,
    /// Per-user theme override; null = persona preset / system default.
    pub theme_id: Option<String>,
    /// Admin-set content ceiling; null = unrestricted. Read-only for the
    /// profile owner.
    pub max_content_rating: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl ProfileResponse {
    /// Build from a domain profile.
    pub fn from_profile(profile: &mariner_core::Profile) -> Self {
        ProfileResponse {
            id: profile.id.to_string(),
            display_name: profile.display_name.clone(),
            kind: profile.kind.as_str().to_owned(),
            avatar_key: profile.avatar_key.clone(),
            theme_id: profile.theme_id.clone(),
            max_content_rating: profile.max_content_rating.clone(),
            created_at: profile.created_at,
            updated_at: profile.updated_at,
        }
    }
}

/// A user account as exposed via the API. Password hashes and the PIN hash
/// are never included.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct UserResponse {
    /// Most recent session activity, populated on the admin user list only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<i64>,
    pub id: String,
    pub username: String,
    /// Display name; null when the user hasn't set one.
    pub display_name: Option<String>,
    /// Whether this account has admin privileges.
    pub is_admin: bool,
    /// The account's viewer profile — persona, avatar, and content ceiling.
    pub profile: ProfileResponse,
    pub created_at: i64,
    pub updated_at: i64,
}

impl UserResponse {
    pub fn from_listing(entry: &mariner_core::services::UserListing) -> Self {
        Self {
            last_seen_at: entry.last_seen_at,
            ..Self::from_user_and_profile(&entry.user, &entry.profile)
        }
    }

    /// Build a UserResponse from a user and its profile. The content ceiling
    /// is a profile property; the account carries only credential-context
    /// fields.
    pub fn from_user_and_profile(
        user: &mariner_core::User,
        profile: &mariner_core::Profile,
    ) -> Self {
        UserResponse {
            last_seen_at: None,
            id: user.id.to_string(),
            username: user.username.clone(),
            display_name: user.display_name.clone(),
            is_admin: user.is_admin,
            profile: ProfileResponse::from_profile(profile),
            created_at: user.created_at,
            updated_at: user.updated_at,
        }
    }
}

/// One profile preference with its effective value and provenance.
#[derive(Debug, Serialize, ToSchema)]
pub struct PreferenceValueResponse {
    pub key: String,
    pub value: serde_json::Value,
    /// "default" | "profile".
    pub source: String,
    /// "bool" | "percent" | "int" | "language" | "oneof".
    pub kind: String,
    /// "interface" | "playback" | "subtitles" | "accessibility" | "discovery" | "onboarding".
    pub section: String,
    /// Allowed tokens for a `oneof` preference (empty otherwise) — sourced
    /// from the registry so the client never hardcodes the option list.
    pub options: Vec<String>,
    /// Inclusive lower bound for an `int` preference (`null` otherwise) —
    /// sourced from the registry so a range control never hardcodes the limit.
    pub min: Option<i64>,
    /// Inclusive upper bound for an `int` preference (`null` otherwise).
    pub max: Option<i64>,
    /// Hidden preferences carry product state the client reads but must never
    /// render as a settings control.
    pub hidden: bool,
}

/// Every registered preference for the caller's profile.
#[derive(Debug, Serialize, ToSchema)]
pub struct PreferencesResponse {
    pub preferences: Vec<PreferenceValueResponse>,
}

/// Result of setting or resetting a preference.
#[derive(Debug, Serialize, ToSchema)]
pub struct PreferenceAppliedResponse {
    pub key: String,
    pub value: serde_json::Value,
    pub source: String,
    pub applied: bool,
}

/// Result of a successful self-service password change.
#[derive(Debug, Serialize, ToSchema)]
pub struct ChangePasswordResponse {
    /// Always `"password_changed"`.
    pub status: String,
}

impl ChangePasswordResponse {
    /// The single success shape — keeps the status literal out of call sites.
    pub fn changed() -> Self {
        ChangePasswordResponse {
            status: "password_changed".to_owned(),
        }
    }
}

impl PreferenceValueResponse {
    /// Build from a service preference value.
    pub fn from_value(v: &mariner_core::services::PreferenceValue) -> Self {
        PreferenceValueResponse {
            key: v.def.key.to_owned(),
            value: v.value.clone(),
            source: match v.source {
                mariner_core::preferences::PreferenceSource::Default => "default",
                mariner_core::preferences::PreferenceSource::Profile => "profile",
            }
            .to_owned(),
            kind: v.def.kind.as_str().to_owned(),
            section: v.def.section.as_str().to_owned(),
            options: v
                .def
                .kind
                .options()
                .iter()
                .map(|token| (*token).to_owned())
                .collect(),
            min: v.def.kind.bounds().map(|(min, _)| min),
            max: v.def.kind.bounds().map(|(_, max)| max),
            hidden: v.def.hidden,
        }
    }
}

impl PreferenceAppliedResponse {
    /// Build from a service applied value; `applied` is always true on success.
    pub fn from_applied(a: mariner_core::services::profile::PreferenceApplied) -> Self {
        PreferenceAppliedResponse {
            key: a.key,
            value: a.value,
            source: match a.source {
                mariner_core::preferences::PreferenceSource::Default => "default",
                mariner_core::preferences::PreferenceSource::Profile => "profile",
            }
            .to_owned(),
            applied: true,
        }
    }
}

/// A guest share token as exposed to admins.
///
/// The raw token value is returned **only once**, in the create response, so
/// the admin can build the share link. List responses never contain it; they
/// expose the opaque `id` for revoke/purge. `expires_at` is `null` for
/// never-expiring tokens; `revoked_at` is `null` while the token is active.
#[derive(Debug, Serialize, ToSchema)]
pub struct ShareTokenResponse {
    /// Opaque management id — the key for revoke/purge.
    pub id: String,
    /// The raw token value — present only in the create response.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// `"library"`, `"item"`, or `"server"` — what the token grants access to.
    pub scope_type: String,
    /// The shared library id (`scope_type == "library"`); null otherwise.
    pub library_id: Option<String>,
    /// The shared item id (`scope_type == "item"`); null otherwise.
    pub item_id: Option<String>,
    /// The admin account that issued the token.
    pub created_by: String,
    pub created_at: i64,
    /// Token expiry (Unix seconds); null = never expires.
    pub expires_at: Option<i64>,
    /// Revocation timestamp (Unix seconds); null = active.
    pub revoked_at: Option<i64>,
}

impl ShareTokenResponse {
    /// Build a list-safe `ShareTokenResponse`; the raw token is never included.
    pub fn from_token(token: &ShareToken) -> Self {
        ShareTokenResponse {
            id: token.id.to_string(),
            token: None,
            scope_type: token.scope.as_str().to_owned(),
            library_id: token.library_id.as_ref().map(|id| id.to_string()),
            item_id: token.item_id.as_ref().map(|id| id.to_string()),
            created_by: token.created_by.to_string(),
            created_at: token.created_at,
            expires_at: token.expires_at,
            revoked_at: token.revoked_at,
        }
    }

    /// Build the one-time create response carrying the raw share-link token.
    pub fn from_created(token: &ShareToken, raw_token: &str) -> Self {
        let mut response = Self::from_token(token);
        response.token = Some(raw_token.to_owned());
        response
    }
}

/// The guest-side payload for a valid share token — the landing
/// info a guest UI renders from a share link. Exactly one of `library` /
/// `item` / `libraries` is present, matching `scope_type`.
#[derive(Debug, Serialize, ToSchema)]
pub struct GuestShareResponse {
    /// `"library"`, `"item"`, or `"server"`.
    pub scope_type: String,
    /// The shared library (with item count); present for library tokens.
    pub library: Option<LibraryResponse>,
    /// The shared item; present for item tokens.
    pub item: Option<ItemResponse>,
    /// The shared libraries; present for server tokens (one entry per library).
    pub libraries: Option<Vec<LibraryResponse>>,
    /// Token expiry (Unix seconds); null = never expires.
    pub expires_at: Option<i64>,
}

impl GuestShareResponse {
    /// Build the guest payload for a library-scoped token.
    pub fn for_library(library: LibraryResponse, expires_at: Option<i64>) -> Self {
        GuestShareResponse {
            scope_type: "library".into(),
            library: Some(library),
            item: None,
            libraries: None,
            expires_at,
        }
    }

    /// Build the guest payload for an item-scoped token.
    pub fn for_item(item: ItemResponse, expires_at: Option<i64>) -> Self {
        GuestShareResponse {
            scope_type: "item".into(),
            library: None,
            item: Some(item),
            libraries: None,
            expires_at,
        }
    }

    /// Build the guest payload for a server-scoped token: every library.
    pub fn for_server(libraries: Vec<LibraryResponse>, expires_at: Option<i64>) -> Self {
        GuestShareResponse {
            scope_type: "server".into(),
            library: None,
            item: None,
            libraries: Some(libraries),
            expires_at,
        }
    }
}

/// OIDC status as exposed to admins — identity and provisioning flag only,
/// never the client secret.
#[derive(Debug, Serialize, ToSchema)]
pub struct OidcStatusResponse {
    pub issuer_url: Option<String>,
    pub auto_provision: bool,
}

impl OidcStatusResponse {
    pub fn from_status(o: &mariner_core::services::OidcStatus) -> Self {
        OidcStatusResponse {
            issuer_url: o.issuer_url.clone(),
            auto_provision: o.auto_provision,
        }
    }
}

/// One session as exposed to the admin device list.
///
/// Carries the opaque session `id` (the revoke key) and **never** the raw
/// bearer token — the token lives only in the httpOnly cookie and the
/// server-side table.
#[derive(Debug, Serialize, ToSchema)]
pub struct SessionResponse {
    /// Opaque session id — the key for `DELETE /sessions/{id}`.
    pub id: String,
    pub user_id: String,
    pub username: String,
    pub display_name: Option<String>,
    /// The device this session belongs to, when known.
    pub device_id: Option<String>,
    /// Auto-derived device label ("Chrome on macOS"); null when unrecognised.
    pub device_label: Option<String>,
    /// User-set device name, when the owner renamed it.
    pub device_name: Option<String>,
    pub platform: Option<String>,
    pub browser: Option<String>,
    /// Unix seconds of the session's last recorded activity.
    pub last_seen_at: i64,
    pub created_at: i64,
    pub expires_at: i64,
    /// True when this is the requesting admin's own session.
    pub is_current: bool,
}

impl SessionResponse {
    /// Build a session DTO; the opaque session id marks the caller's own session.
    pub fn from_session(
        s: &mariner_core::SessionWithUser,
        current_session_id: &mariner_core::SessionId,
    ) -> Self {
        SessionResponse {
            id: s.id.to_string(),
            user_id: s.user_id.to_string(),
            username: s.username.clone(),
            display_name: s.display_name.clone(),
            device_id: s.device_id.as_ref().map(ToString::to_string),
            device_label: s.device_label.clone(),
            device_name: s.device_name.clone(),
            platform: s.device_platform.clone(),
            browser: s.device_browser.clone(),
            last_seen_at: s.last_seen_at,
            created_at: s.created_at,
            expires_at: s.expires_at,
            is_current: &s.id == current_session_id,
        }
    }
}

/// One client device as exposed to the device list. The owner identity fields
/// are present on the admin list and absent (`null`) on the self list.
#[derive(Debug, Serialize, ToSchema)]
pub struct DeviceResponse {
    pub id: String,
    pub user_id: String,
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub kind: String,
    pub label: Option<String>,
    pub name: Option<String>,
    pub platform: Option<String>,
    pub browser: Option<String>,
    pub model: Option<String>,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
    pub session_count: i64,
    pub active_session_count: i64,
}

impl DeviceResponse {
    /// The self list has no owner identity to show.
    pub fn from_counts(d: &mariner_core::DeviceWithCounts) -> Self {
        DeviceResponse {
            id: d.id.to_string(),
            user_id: d.user_id.to_string(),
            username: None,
            display_name: None,
            kind: d.kind.clone(),
            label: d.label.clone(),
            name: d.name.clone(),
            platform: d.platform.clone(),
            browser: d.browser.clone(),
            model: d.model.clone(),
            first_seen_at: d.first_seen_at,
            last_seen_at: d.last_seen_at,
            session_count: d.session_count,
            active_session_count: d.active_session_count,
        }
    }

    /// The admin list carries the owning user.
    pub fn from_admin(d: &mariner_core::DeviceWithUser) -> Self {
        DeviceResponse {
            id: d.id.to_string(),
            user_id: d.user_id.to_string(),
            username: Some(d.username.clone()),
            display_name: d.display_name.clone(),
            kind: d.kind.clone(),
            label: d.label.clone(),
            name: d.name.clone(),
            platform: d.platform.clone(),
            browser: d.browser.clone(),
            model: d.model.clone(),
            first_seen_at: d.first_seen_at,
            last_seen_at: d.last_seen_at,
            session_count: d.session_count,
            active_session_count: d.active_session_count,
        }
    }
}

/// Per-user watch totals for the user-detail Stats tab.
#[derive(Debug, Serialize, ToSchema)]
pub struct UserStatsResponse {
    pub total_watched_seconds: i64,
    pub total_completed_items: i64,
    /// Total completed viewings, rewatches included.
    pub total_plays: i64,
    pub monthly: Vec<MonthlyStatResponse>,
}

impl UserStatsResponse {
    pub fn from_stats(s: &mariner_core::UserWatchStats) -> Self {
        UserStatsResponse {
            total_watched_seconds: s.total_watched_seconds,
            total_completed_items: s.total_completed_items,
            total_plays: s.total_plays,
            monthly: s
                .monthly
                .iter()
                .map(MonthlyStatResponse::from_month)
                .collect(),
        }
    }
}

/// Per-library slice of the admin watch-stats breakdown.
#[derive(Debug, Serialize, ToSchema)]
pub struct LibraryStatResponse {
    pub library_id: String,
    pub library_name: String,
    pub watched_seconds: i64,
    pub completed_items: i64,
    /// Total completed viewings in this library, rewatches included.
    pub plays: i64,
}

impl LibraryStatResponse {
    fn from_stat(s: &mariner_core::LibraryWatchStat) -> Self {
        LibraryStatResponse {
            library_id: s.library_id.to_string(),
            library_name: s.library_name.clone(),
            watched_seconds: s.watched_seconds,
            completed_items: s.completed_items,
            plays: s.plays,
        }
    }
}

/// One most-watched title in the admin watch-stats breakdown.
#[derive(Debug, Serialize, ToSchema)]
pub struct TopTitleResponse {
    pub media_item_id: String,
    pub title: String,
    pub poster_url: Option<String>,
    pub watched_seconds: i64,
    /// Completed viewings of this title, rewatches included.
    pub plays: i64,
}

impl TopTitleResponse {
    fn from_title(t: &mariner_core::TopWatchedTitle) -> Self {
        TopTitleResponse {
            media_item_id: t.media_item_id.to_string(),
            title: t.title.clone(),
            // Only rewrite the poster when the item has artwork; `None` keeps
            // the web's text fallback.
            poster_url: t
                .poster_url
                .as_ref()
                .map(|_| format!("/api/v1/items/{}/images/poster", t.media_item_id)),
            watched_seconds: t.watched_seconds,
            plays: t.plays,
        }
    }
}

/// Rich watch stats for one user — the admin user-detail Stats tab.
#[derive(Debug, Serialize, ToSchema)]
pub struct AdminUserStatsResponse {
    pub total_watched_seconds: i64,
    pub total_completed_items: i64,
    /// Total completed viewings, rewatches included.
    pub total_plays: i64,
    /// Distinct titles with current progress or at least one lifetime play.
    /// Older servers omit this completion-rate denominator.
    #[schema(required = false)]
    pub total_started_items: i64,
    pub in_progress_items: i64,
    pub monthly: Vec<MonthlyStatResponse>,
    pub library_breakdown: Vec<LibraryStatResponse>,
    pub top_titles: Vec<TopTitleResponse>,
}

impl AdminUserStatsResponse {
    pub fn from_admin_stats(s: &mariner_core::AdminUserWatchStats) -> Self {
        AdminUserStatsResponse {
            total_watched_seconds: s.totals.total_watched_seconds,
            total_completed_items: s.totals.total_completed_items,
            total_plays: s.totals.total_plays,
            total_started_items: s.total_started_items,
            in_progress_items: s.in_progress_items,
            monthly: s
                .totals
                .monthly
                .iter()
                .map(MonthlyStatResponse::from_month)
                .collect(),
            library_breakdown: s
                .library_breakdown
                .iter()
                .map(LibraryStatResponse::from_stat)
                .collect(),
            top_titles: s
                .top_titles
                .iter()
                .map(TopTitleResponse::from_title)
                .collect(),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct RegistrationStatus {
    pub registration_open: bool,
}

impl RegistrationStatus {
    pub fn new(registration_open: bool) -> Self {
        Self { registration_open }
    }
}

#[derive(Serialize, ToSchema)]
pub struct SetupStatus {
    pub setup_completed: bool,
    pub has_libraries: bool,
}

impl SetupStatus {
    pub fn new(status: mariner_core::services::ops::installation::SetupStatus) -> Self {
        Self {
            setup_completed: status.setup_completed,
            has_libraries: status.has_libraries,
        }
    }
}
