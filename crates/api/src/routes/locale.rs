//! Locale boot payload: exposes the server default language, the request's
//! Accept-Language header, and (when signed in) the profile's interface
//! language to the render-blocking script before the SPA boots.

use crate::error::ApiError;
use crate::middleware::OptionalAuthUser;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use mariner_core::preferences::UI_LANGUAGE_KEY;
use serde::Serialize;

/// Routes for `/api/v1/locale/*`.
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/locale/boot.js", get(locale_boot_script))
}

#[derive(Debug, Serialize)]
struct LocaleBootPayload {
    #[serde(rename = "serverDefault")]
    server_default: String,
    #[serde(rename = "acceptLanguage")]
    accept_language: String,
    #[serde(rename = "profileLanguage")]
    profile_language: String,
}

/// Render-blocking boot script for interface language selection. Public because
/// the login and guest pages also need the server default and device language.
#[utoipa::path(
    get,
    path = "/api/v1/locale/boot.js",
    tag = "locale",
    responses(
        (status = 200, description = "JavaScript that exposes the locale boot payload", content_type = "application/javascript"),
    ),
    security((), ("bearerAuth" = []), ("cookieAuth" = []))
)]
pub async fn locale_boot_script(
    State(state): State<crate::AppState>,
    auth: OptionalAuthUser,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let server_default = state.config_store.effective().server.default_language;
    let accept_language = headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let profile_language = match auth.profile {
        Some(profile) => match state.profile_service.preferences(profile.id).await {
            Ok(prefs) => prefs
                .into_iter()
                .find(|pref| pref.def.key == UI_LANGUAGE_KEY)
                .and_then(|pref| pref.value.as_str().map(str::to_owned))
                .unwrap_or_default(),
            Err(err) => {
                tracing::warn!(%err, "locale boot profile preference read failed");
                String::new()
            }
        },
        None => String::new(),
    };

    let payload = serde_json::to_string(&LocaleBootPayload {
        server_default,
        accept_language,
        profile_language,
    })
    .map_err(|err| ApiError::Internal(format!("serialize locale boot payload: {err}")))?
    // U+2028/U+2029 are JavaScript line terminators; escape them so an
    // Accept-Language value cannot break this inline script.
    .replace('\u{2028}', "\\u2028")
    .replace('\u{2029}', "\\u2029");
    let script = format!("window.__MARINER_LOCALE__={payload};");

    Response::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::VARY, "Cookie, Authorization, Accept-Language")
        .body(axum::body::Body::from(script.into_bytes()))
        .map_err(|err| ApiError::Internal(format!("build locale boot response: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use mariner_core::config::find_setting_def;
    use tower::util::ServiceExt;

    fn parse_payload(script: &str) -> serde_json::Value {
        let json = script
            .strip_prefix("window.__MARINER_LOCALE__=")
            .and_then(|rest| rest.strip_suffix(';'))
            .expect("boot script payload shape");
        serde_json::from_str(json).expect("boot script payload JSON")
    }

    async fn get_script(
        app: &axum::Router,
        token: Option<&str>,
        bearer: Option<&str>,
        accept: &str,
    ) -> serde_json::Value {
        let mut request = Request::builder()
            .uri("/api/v1/locale/boot.js")
            .header(header::ACCEPT_LANGUAGE, accept);
        if let Some(token) = token {
            request = request.header("cookie", format!("mariner_session={token}"));
        }
        if let Some(bearer) = bearer {
            request = request.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
        }
        let res = app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()[header::VARY],
            "Cookie, Authorization, Accept-Language"
        );
        assert_eq!(
            res.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/javascript; charset=utf-8")
        );
        assert_eq!(
            res.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some("no-store")
        );
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        parse_payload(std::str::from_utf8(&bytes).unwrap())
    }

    #[tokio::test]
    async fn boot_script_is_public_and_exposes_defaults_and_accept_language() {
        let (state, _token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let payload = get_script(&app, None, None, "fr-CA,fr;q=0.9,en;q=0.8").await;
        assert_eq!(payload["serverDefault"], "en");
        assert_eq!(payload["acceptLanguage"], "fr-CA,fr;q=0.9,en;q=0.8");
        assert_eq!(payload["profileLanguage"], "");
    }

    #[tokio::test]
    async fn boot_script_includes_the_profile_language_when_signed_in() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router()
            .merge(crate::routes::me::router())
            .with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/me/preferences/interface.language")
                    .header("cookie", format!("mariner_session={token}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"value":"fr"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let payload = get_script(&app, Some(&token), None, "de-DE,de;q=0.9").await;
        assert_eq!(payload["profileLanguage"], "fr");
        assert_eq!(payload["acceptLanguage"], "de-DE,de;q=0.9");

        let bearer = get_script(&app, Some("invalid"), Some(&token), "de").await;
        assert_eq!(bearer["profileLanguage"], "fr");

        // An invalid bearer must not expose the cookie holder's preferences.
        let anonymous = get_script(&app, Some(&token), Some("invalid"), "de").await;
        assert_eq!(anonymous["profileLanguage"], "");
        assert_eq!(anonymous["acceptLanguage"], "de");
    }

    #[tokio::test]
    async fn boot_script_reflects_the_runtime_server_default_setting() {
        let (state, _token, _db) = authenticated_test_state().await;
        let def = find_setting_def("server.default_language").expect("registered setting");
        state
            .config_store
            .set(def, &serde_json::json!("de"))
            .expect("set server default language");
        let app = router().with_state(state);

        let payload = get_script(&app, None, None, "").await;
        assert_eq!(payload["serverDefault"], "de");
    }
}
