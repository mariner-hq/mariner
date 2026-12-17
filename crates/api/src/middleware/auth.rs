//! Session authentication middleware: handlers extract [`AuthUser`], and a
//! missing or invalid session is rejected with 401. A session token may be
//! presented either as `Authorization: Bearer <token>` (native clients and API
//! consumers) or in the `mariner_session` cookie (web UI); both resolve the
//! same revocable server-side session.

use async_trait::async_trait;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mariner_core::ContentRestriction;
use mariner_core::services::{LibraryService, ServiceError, Viewer};
use mariner_core::{Profile, User};
use std::convert::Infallible;

/// An authenticated user, extracted from a Bearer token or the session cookie.
/// Handlers use this to know *who* is making the request.
#[derive(Debug, Clone)]
pub struct AuthUser {
    /// The authenticated user account.
    pub user: User,
    /// The account's viewer profile (persona, avatar, content ceiling).
    pub profile: Profile,
    /// The raw session token — used by the logout handler to destroy only
    /// this session, not all of the user's sessions.
    pub session_token: String,
    /// The session's opaque id — recorded as download provenance.
    pub session_id: mariner_core::SessionId,
    /// The browser/app installation this session belongs to, when known.
    pub device_id: Option<mariner_core::DeviceId>,
    /// True while the session-scoped PIN override is active — the
    /// user's content restriction is lifted for this session.
    pub pin_override_active: bool,
    /// Resolved interface/display language for this request (profile override
    /// → Accept-Language → server default → `en`), normalized to a supported
    /// base code. Used server-side for localized metadata selection.
    pub ui_language: String,
}

impl AuthUser {
    /// Convenience: user id.
    pub fn id(&self) -> mariner_core::UserId {
        self.user.id.clone()
    }

    /// Convenience: is this user an admin?
    pub fn is_admin(&self) -> bool {
        self.user.is_admin
    }

    /// Resolve the read-path viewer context for this session: the parental
    /// ceiling plus the granted-library scope. One helper so every content
    /// read enforces the same two filters instead of re-deriving them.
    pub async fn viewer(&self, libraries: &LibraryService) -> Result<Viewer, ServiceError> {
        let allowed = libraries
            .accessible_library_ids(self.is_admin(), &self.id())
            .await?;
        match allowed {
            None => Ok(Viewer::admin(self.id())),
            Some(grants) => Ok(Viewer::standard(
                self.id(),
                ContentRestriction::for_session(
                    self.is_admin(),
                    self.profile.max_content_rating.as_deref(),
                    self.pin_override_active,
                ),
                grants,
            )),
        }
    }
}

/// Rejection for missing/invalid sessions. Axum converts this to a 401 JSON
/// response via its `IntoResponse` impl.
pub struct AuthRejection;

impl IntoResponse for AuthRejection {
    fn into_response(self) -> Response {
        let body = serde_json::json!({
            "code": "unauthorized",
            "message": "authentication required"
        });
        (StatusCode::UNAUTHORIZED, axum::Json(body)).into_response()
    }
}

#[async_trait]
impl FromRequestParts<crate::AppState> for AuthUser {
    type Rejection = AuthRejection;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &crate::AppState,
    ) -> Result<Self, Self::Rejection> {
        let Some(token) = extract_session_token(&parts.headers) else {
            return Err(AuthRejection);
        };

        match state.auth_service.validate_session(&token).await {
            Ok(session) => {
                record_activity(state, &session);
                let profile_pref = profile_language(state, &session.profile).await;
                let accept = parts
                    .headers
                    .get(header::ACCEPT_LANGUAGE)
                    .and_then(|v| v.to_str().ok());
                let server_default = state
                    .config_store
                    .effective()
                    .server
                    .default_language
                    .clone();
                let ui_language =
                    resolve_ui_language(profile_pref.as_deref(), accept, &server_default);
                Ok(AuthUser {
                    user: session.user,
                    profile: session.profile,
                    session_token: token,
                    session_id: session.session_id,
                    device_id: session.device_id,
                    pin_override_active: session.pin_override_active,
                    ui_language,
                })
            }
            Err(_) => Err(AuthRejection),
        }
    }
}

/// Best-effort session/device last-seen stamp, off the request path. Stale
/// requests only: a fresh stamp (< the session touch interval) returns before
/// spawning anything, so the request path does no DB work and the roll-up stays
/// at ≤ one write per session per minute.
fn record_activity(state: &crate::AppState, session: &mariner_core::services::ValidatedSession) {
    let Ok(now) = mariner_core::util::now_secs() else {
        return;
    };
    if now.saturating_sub(session.last_seen_at)
        < mariner_core::services::SESSION_TOUCH_INTERVAL_SECONDS
    {
        return;
    }
    let auth = state.auth_service.clone();
    let devices = state.device_service.clone();
    let session_id = session.session_id.clone();
    let device_id = session.device_id.clone();
    let last_seen_at = session.last_seen_at;
    tokio::spawn(async move {
        // `touch_session` owns the throttle; the pre-check above is only a cheap short-circuit.
        if auth
            .touch_session(&session_id, last_seen_at, now)
            .await
            .is_ok()
            && let Some(device_id) = device_id
        {
            let _ = devices.touch(&device_id, now).await;
        }
    });
}

/// Extract the session credential from the request headers.
///
/// A `Bearer <token>` `Authorization` header is authoritative when present: it
/// is the sole credential for the request, so an empty or invalid bearer token
/// never falls back to a valid cookie. With no `Authorization` header (or a
/// non-Bearer scheme) the `mariner_session` cookie is used.
fn extract_session_token(headers: &HeaderMap) -> Option<String> {
    if let Some(token) = extract_bearer_token(headers) {
        return (!token.is_empty()).then_some(token);
    }
    headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(extract_session_cookie)
}

/// Extract a Bearer token from the `Authorization` header.
///
/// `None` means no Bearer credential was attempted (header absent or another
/// auth scheme); `Some("")` means a Bearer header was present but carried no
/// valid token (empty, malformed, or non-UTF-8 bytes). The scheme is matched
/// case-insensitively per RFC 9110.
fn extract_bearer_token(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?;
    let Ok(value) = value.to_str() else {
        // A non-UTF-8 Authorization header is a malformed credential attempt,
        // not an absent header: never fall back to the session cookie.
        return Some(String::new());
    };
    let trimmed = value.trim();
    let (scheme, token) = trimmed
        .split_once(|c: char| c.is_ascii_whitespace())
        .unwrap_or((trimmed, ""));
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    Some(token.trim().to_owned())
}

/// Extract the value of the `mariner_session` cookie from a `Cookie` header.
///
/// RFC 6265 allows quoted values (`mariner_session="<token>"`); both the
/// quoted and bare forms are accepted (with quotes stripped) so a
/// standards-faithful client can't be locked out.
fn extract_session_cookie(cookie_header: &str) -> Option<String> {
    for pair in cookie_header.split(';') {
        let pair = pair.trim();
        if let Some((key, value)) = pair.split_once('=') {
            if key.trim() != "mariner_session" {
                continue;
            }
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(value);
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    None
}

/// An optional auth user extractor — does NOT reject the request when the
/// user is anonymous. The handler decides what to do. Useful for endpoints
/// that behave differently for logged-in vs anonymous users.
#[derive(Debug, Clone)]
pub struct OptionalAuthUser {
    pub user: Option<User>,
    /// The caller's viewer profile when signed in — used by public surfaces
    /// that still personalize (e.g. the theme boot payload).
    pub profile: Option<Profile>,
    /// Resolved interface/display language (same precedence as [`AuthUser`]).
    pub ui_language: String,
}

#[async_trait]
impl FromRequestParts<crate::AppState> for OptionalAuthUser {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &crate::AppState,
    ) -> Result<Self, Self::Rejection> {
        let accept = parts
            .headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok());
        let server_default = state
            .config_store
            .effective()
            .server
            .default_language
            .clone();
        let Some(token) = extract_session_token(&parts.headers) else {
            return Ok(OptionalAuthUser {
                user: None,
                profile: None,
                ui_language: resolve_ui_language(None, accept, &server_default),
            });
        };

        match state.auth_service.validate_session(&token).await {
            Ok(session) => {
                let profile_pref = profile_language(state, &session.profile).await;
                let ui_language =
                    resolve_ui_language(profile_pref.as_deref(), accept, &server_default);
                Ok(OptionalAuthUser {
                    user: Some(session.user),
                    profile: Some(session.profile),
                    ui_language,
                })
            }
            Err(_) => Ok(OptionalAuthUser {
                user: None,
                profile: None,
                ui_language: resolve_ui_language(None, accept, &server_default),
            }),
        }
    }
}

async fn profile_language(state: &crate::AppState, profile: &Profile) -> Option<String> {
    match state.profile_service.preferences(profile.id.clone()).await {
        Ok(prefs) => prefs
            .into_iter()
            .find(|p| p.def.key == mariner_core::preferences::UI_LANGUAGE_KEY)
            .and_then(|p| p.value.as_str().map(str::to_owned)),
        Err(_) => None,
    }
}

/// Resolve the viewer's display language server-side: profile override →
/// Accept-Language → server default → `en`, normalized to a supported base
/// code.
pub(crate) fn resolve_ui_language(
    profile_pref: Option<&str>,
    accept_language: Option<&str>,
    server_default: &str,
) -> String {
    let supported = |raw: &str| {
        mariner_core::normalize_language(raw)
            .filter(|code| mariner_core::is_supported_metadata_language(code))
    };
    if let Some(code) = profile_pref.and_then(supported) {
        return code;
    }
    if let Some(header) = accept_language {
        let mut candidates: Vec<(f32, usize, String)> = Vec::new();
        for (order, segment) in header.split(',').enumerate() {
            let mut parts = segment.split(';').map(str::trim);
            let Some(tag) = parts.next() else { continue };
            if tag.is_empty() || tag == "*" {
                continue;
            }
            let mut q = 1.0_f32;
            for param in parts {
                if let Some(value) = param.to_ascii_lowercase().strip_prefix("q=")
                    && let Ok(parsed) = value.parse::<f32>()
                {
                    q = parsed;
                }
            }
            if q <= 0.0 {
                continue;
            }
            if let Some(code) = supported(tag) {
                candidates.push((q, order, code));
            }
        }
        candidates.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        if let Some((_, _, code)) = candidates.into_iter().next() {
            return code;
        }
    }
    supported(server_default).unwrap_or_else(|| "en".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_returns_token_from_cookie_header() {
        assert_eq!(
            extract_session_cookie("mariner_session=abc123; other=val"),
            Some("abc123".to_owned())
        );
    }

    #[test]
    fn extract_returns_none_when_cookie_missing() {
        assert_eq!(extract_session_cookie("other=val"), None);
    }

    #[test]
    fn extract_returns_none_for_empty_value() {
        assert_eq!(extract_session_cookie("mariner_session="), None);
    }

    #[test]
    fn extract_handles_whitespace() {
        assert_eq!(
            extract_session_cookie(" mariner_session = mytoken ; foo=bar"),
            Some("mytoken".to_owned())
        );
    }

    #[test]
    fn extract_handles_quoted_values() {
        assert_eq!(
            extract_session_cookie("mariner_session=\"quoted-token\"; other=val"),
            Some("quoted-token".to_owned())
        );
    }

    fn headers_with(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(
                axum::http::HeaderName::from_bytes(name.as_bytes()).expect("valid header name"),
                axum::http::HeaderValue::from_str(value).expect("valid header value"),
            );
        }
        headers
    }

    #[test]
    fn extract_bearer_token_accepts_case_insensitive_scheme_and_trims() {
        let headers = headers_with(&[("authorization", "  bEaReR   abc123  ")]);
        assert_eq!(extract_session_token(&headers), Some("abc123".to_owned()));
    }

    #[test]
    fn extract_prefers_bearer_over_session_cookie() {
        let headers = headers_with(&[
            ("authorization", "Bearer bearer-token"),
            ("cookie", "mariner_session=cookie-token"),
        ]);
        assert_eq!(
            extract_session_token(&headers),
            Some("bearer-token".to_owned())
        );
    }

    #[test]
    fn extract_uses_cookie_when_authorization_is_absent_or_not_bearer() {
        let absent = headers_with(&[("cookie", "mariner_session=cookie-token")]);
        assert_eq!(
            extract_session_token(&absent),
            Some("cookie-token".to_owned())
        );

        let basic = headers_with(&[
            ("authorization", "Basic dXNlcjpwYXNz"),
            ("cookie", "mariner_session=cookie-token"),
        ]);
        assert_eq!(
            extract_session_token(&basic),
            Some("cookie-token".to_owned())
        );
    }

    #[test]
    fn extract_does_not_fall_back_from_malformed_bearer_to_cookie() {
        for value in ["Bearer", "Bearer ", "Bearer\t"] {
            let headers = headers_with(&[
                ("authorization", value),
                ("cookie", "mariner_session=cookie-token"),
            ]);
            assert_eq!(
                extract_session_token(&headers),
                None,
                "malformed '{value}' must not fall back to the cookie"
            );
        }
    }

    #[test]
    fn extract_returns_none_when_no_credential_is_present() {
        assert_eq!(extract_session_token(&HeaderMap::new()), None);
        let other = headers_with(&[("cookie", "other=val")]);
        assert_eq!(extract_session_token(&other), None);
    }

    #[test]
    fn extract_does_not_fall_back_from_non_utf8_authorization_to_cookie() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            axum::http::HeaderValue::from_bytes(b"Bearer \xff")
                .expect("opaque header bytes are accepted"),
        );
        headers.insert(
            header::COOKIE,
            axum::http::HeaderValue::from_static("mariner_session=cookie-token"),
        );
        assert_eq!(
            extract_session_token(&headers),
            None,
            "a non-UTF-8 Authorization header must not fall back to the cookie"
        );
    }
    #[test]
    fn resolve_ui_language_precedence_and_fallback() {
        assert_eq!(resolve_ui_language(Some("ar"), Some("fr-FR"), "de"), "ar");
        assert_eq!(
            resolve_ui_language(None, Some("fr-FR,ar;q=0.5"), "de"),
            "fr"
        );
        assert_eq!(resolve_ui_language(None, None, "de"), "de");
        assert_eq!(resolve_ui_language(None, Some("ja"), "xx"), "en");
    }
}
