//! Authentication middleware — protects endpoints that require a logged-in user.
//!
//! Handlers extract [`AuthUser`] via `FromRequestParts`. If no valid session is
//! present, the request is rejected with 401.
//!
//! The session token is read from a cookie (`mariner_session`). Server-side
//! sessions are the design choice — simpler to revoke/audit than stateless JWTs
//! for a self-hosted, single-instance server.

use async_trait::async_trait;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use mariner_core::services::{LibraryService, ServiceError, Viewer};
use mariner_core::ContentRestriction;
use mariner_core::{Profile, User};
use std::convert::Infallible;

/// An authenticated user, extracted from the session cookie. Handlers use
/// this to know *who* is making the request.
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
        let token = parts
            .headers
            .get("cookie")
            .and_then(|v| v.to_str().ok())
            .and_then(extract_session_cookie);

        let Some(token) = token else {
            return Err(AuthRejection);
        };

        match state.auth_service.validate_session(&token).await {
            Ok(session) => {
                record_activity(state, &session);
                Ok(AuthUser {
                    user: session.user,
                    profile: session.profile,
                    session_token: token,
                    session_id: session.session_id,
                    device_id: session.device_id,
                    pin_override_active: session.pin_override_active,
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
        // `touch_session` owns the throttle; the pre-check above is a cheap
        // short-circuit only.
        if auth
            .touch_session(&session_id, last_seen_at, now)
            .await
            .is_ok()
        {
            if let Some(device_id) = device_id {
                let _ = devices.touch(&device_id, now).await;
            }
        }
    });
}

/// Extract the value of the `mariner_session` cookie from a `Cookie` header.
///
/// RFC 6265 allows quoted values (`mariner_session="<token>"`); both the
/// quoted and bare forms are accepted so a standards-faithful client can't be
/// locked out (audit finding: the parser previously passed quotes through).
fn extract_session_cookie(cookie_header: &str) -> Option<String> {
    for pair in cookie_header.split(';') {
        let pair = pair.trim();
        if let Some((key, value)) = pair.split_once('=') {
            if key.trim() != "mariner_session" {
                continue;
            }
            let value = value.trim();
            // Strip one layer of surrounding double quotes if present.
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
}

#[async_trait]
impl FromRequestParts<crate::AppState> for OptionalAuthUser {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &crate::AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get("cookie")
            .and_then(|v| v.to_str().ok())
            .and_then(extract_session_cookie);

        let Some(token) = token else {
            return Ok(OptionalAuthUser {
                user: None,
                profile: None,
            });
        };

        match state.auth_service.validate_session(&token).await {
            Ok(session) => Ok(OptionalAuthUser {
                user: Some(session.user),
                profile: Some(session.profile),
            }),
            Err(_) => Ok(OptionalAuthUser {
                user: None,
                profile: None,
            }),
        }
    }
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
}
