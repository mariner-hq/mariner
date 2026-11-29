//! Jellyfin access-token extraction and the authenticated-viewer context.
//!
//! Mariner's server-side session token is the Jellyfin access token: login
//! mints one through [`AuthService`](mariner_core::services::AuthService) and
//! every later request resolves it back to the same session. There is no
//! second credential store and no JWT.
//!
//! Token channels, in Jellyfin's own precedence order:
//!
//! 1. `Authorization: MediaBrowser ..., Token="..."` — the modern scheme
//!    documented at <https://api.jellyfin.org> and in the Jellyfin API
//!    authorization guide.
//! 2. `X-Emby-Token` / `X-MediaBrowser-Token` — legacy token-only headers,
//!    still emitted by older clients (Jellyfin gates them behind
//!    `EnableLegacyAuthorization`; the adapter accepts them for compatibility).
//! 3. `ApiKey` / `api_key` query parameter — the documented fallback for
//!    clients that cannot set headers.

use crate::error::AdapterError;
use crate::state::JellyfinState;
use async_trait::async_trait;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderMap, Uri};
use mariner_core::services::Viewer;
use mariner_core::{ContentRestriction, Profile, User, UserId};

/// An authenticated viewer derived from a Mariner session.
#[derive(Debug, Clone)]
pub(crate) struct AuthenticatedUser {
    pub user: User,
    pub profile: Profile,
    pub pin_override_active: bool,
}

impl AuthenticatedUser {
    pub(crate) fn id(&self) -> UserId {
        self.user.id.clone()
    }

    pub(crate) fn is_admin(&self) -> bool {
        self.user.is_admin
    }

    /// The parental ceiling for this session, if any.
    pub(crate) fn restriction(&self) -> Option<ContentRestriction> {
        ContentRestriction::for_session(
            self.is_admin(),
            self.profile.max_content_rating.as_deref(),
            self.pin_override_active,
        )
    }

    /// Resolve the read-path viewer (grant scope + parental ceiling) exactly
    /// as the native API's `AuthUser::viewer` does.
    pub(crate) async fn viewer(&self, state: &JellyfinState) -> Result<Viewer, AdapterError> {
        let allowed = state
            .libraries
            .accessible_library_ids(self.is_admin(), &self.id())
            .await?;
        Ok(match allowed {
            None => Viewer::admin(self.id()),
            Some(grants) => Viewer::standard(self.id(), self.restriction(), grants),
        })
    }
}

#[async_trait]
impl FromRequestParts<JellyfinState> for AuthenticatedUser {
    type Rejection = AdapterError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &JellyfinState,
    ) -> Result<Self, Self::Rejection> {
        let token = extract_token(&parts.headers, &parts.uri).ok_or(AdapterError::Unauthorized)?;

        let session = state
            .auth
            .validate_session(&token)
            .await
            .map_err(|_| AdapterError::Unauthorized)?;

        Ok(AuthenticatedUser {
            user: session.user,
            profile: session.profile,
            pin_override_active: session.pin_override_active,
        })
    }
}

/// Try every supported token channel. The first channel that carries a
/// non-empty token wins; multiple tokens on one request are not combined.
fn extract_token(headers: &HeaderMap, uri: &Uri) -> Option<String> {
    if let Some(value) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        if let Some(token) = token_from_authorization(value) {
            return Some(token);
        }
    }
    for name in ["x-emby-token", "x-media-browser-token"] {
        if let Some(token) = headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            return Some(token.to_owned());
        }
    }
    query_token(uri)
}

/// Parse `Authorization: MediaBrowser Key="value", ...` and return `Token`.
fn token_from_authorization(value: &str) -> Option<String> {
    let (scheme, rest) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("MediaBrowser") {
        return None;
    }
    parse_media_browser_params(rest)
        .into_iter()
        .find(|(key, value)| key == "Token" && !value.trim().is_empty())
        .map(|(_, value)| value)
}

/// Parse the comma-separated `Key="value"` pairs of the MediaBrowser scheme.
///
/// Values may be quoted (the documented form) or bare. Unknown keys are kept
/// and ignored by the caller. Percent-decoding is unnecessary here: Mariner
/// tokens are UUIDs and contain no characters a client would encode.
fn parse_media_browser_params(input: &str) -> Vec<(String, String)> {
    let bytes = input.as_bytes();
    let mut params = Vec::new();
    let mut index = 0_usize;

    while index < bytes.len() {
        while index < bytes.len() && (bytes[index] == b',' || bytes[index].is_ascii_whitespace()) {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }

        let key_start = index;
        while index < bytes.len() && bytes[index] != b'=' {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let key = input[key_start..index].trim().to_owned();
        index += 1; // '='

        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }

        let value = if index < bytes.len() && bytes[index] == b'"' {
            index += 1;
            let value_start = index;
            while index < bytes.len() && bytes[index] != b'"' {
                index += 1;
            }
            let value = input[value_start..index].to_owned();
            if index < bytes.len() {
                index += 1; // closing quote
            }
            value
        } else {
            let value_start = index;
            while index < bytes.len() && bytes[index] != b',' {
                index += 1;
            }
            input[value_start..index].trim().to_owned()
        };

        params.push((key, value));
    }

    params
}

/// `ApiKey` (documented) or `api_key` (legacy) query parameter.
fn query_token(uri: &Uri) -> Option<String> {
    let query = uri.query()?;
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if (key.eq_ignore_ascii_case("ApiKey") || key.eq_ignore_ascii_case("api_key"))
            && !value.is_empty()
        {
            return Some(value.to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modern_authorization_with_token_and_client() {
        let token = token_from_authorization(
            "MediaBrowser Token=\"abc-123\", Client=\"Android TV\", Device=\"Shield\"",
        );
        assert_eq!(token.as_deref(), Some("abc-123"));
    }

    #[test]
    fn parses_token_not_first() {
        let token =
            token_from_authorization("MediaBrowser Client=\"c\", Token=\"tok\", DeviceId=\"d\"");
        assert_eq!(token.as_deref(), Some("tok"));
    }

    #[test]
    fn rejects_non_mediabrowser_scheme() {
        assert_eq!(token_from_authorization("Bearer abc"), None);
        assert_eq!(token_from_authorization("Basic dXNlcjpwYXNz"), None);
    }

    #[test]
    fn authorization_without_token_is_not_a_token_source() {
        assert_eq!(
            token_from_authorization("MediaBrowser Client=\"c\", Device=\"d\""),
            None
        );
    }
}
