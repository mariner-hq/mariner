//! Appearance themes — the read-only catalog and the render-blocking
//! boot payload the SPA loads before its module script.
//!
//! Both routes are public: the login page needs the theme too, and the
//! manifest contains no user data. Profile-specific resolution arrives with
//! the per-profile assignment work; today every session gets the default.

use crate::error::ApiError;
use crate::routes::dto::ThemeSummaryResponse;
use axum::extract::State;
use axum::http::header;
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::services::ThemeRegistry;
use std::sync::Arc;

/// Routes for the theme resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/themes", get(list_themes))
        .route("/api/v1/theme/boot.js", get(theme_boot_script))
}

/// The catalog of available theme packages.
#[utoipa::path(
    get,
    path = "/api/v1/themes",
    tag = "theme",
    responses(
        (status = 200, description = "Available theme packages", body = Vec<ThemeSummaryResponse>),
    )
)]
async fn list_themes(
    State(registry): State<Arc<ThemeRegistry>>,
) -> Json<Vec<ThemeSummaryResponse>> {
    Json(
        registry
            .summaries()
            .into_iter()
            .map(ThemeSummaryResponse::from)
            .collect(),
    )
}

/// Render-blocking boot script: applies the resolved package's CSS variables
/// and layout attributes to `<html>` before the first paint, then exposes the
/// manifest on `window.__MARINER_THEME__` for the SPA.
///
/// Served as a separate same-origin resource (not inline) so the strict CSP
/// stays intact. `no-store` keeps a theme change effective on the next load.
#[utoipa::path(
    get,
    path = "/api/v1/theme/boot.js",
    tag = "theme",
    responses(
        (status = 200, description = "JavaScript that applies the active theme", content_type = "application/javascript"),
        (status = 500, description = "Built-in theme could not be resolved"),
    )
)]
async fn theme_boot_script(
    State(registry): State<Arc<ThemeRegistry>>,
) -> Result<Response, ApiError> {
    let theme = registry
        .resolve(None)
        .map_err(|err| ApiError::Internal(format!("resolve default theme: {err}")))?;
    let payload = serde_json::to_string(&theme)
        .map_err(|err| ApiError::Internal(format!("serialize default theme: {err}")))?;

    // Keep the generated script dependency-free and idempotent: set every
    // token, stamp the layout roles, expose the manifest, nothing else. The
    // `typeScale` dataset key maps to `data-type-scale`.
    let script = format!(
        "(function(){{var t={payload};var r=document.documentElement;\
         r.dataset.theme=t.id;r.dataset.nav=t.layout.nav;r.dataset.density=t.layout.density;\
         r.dataset.content=t.layout.content;r.dataset.hero=t.layout.hero;\
         r.dataset.cards=t.layout.cards;r.dataset.motion=t.layout.motion;\
         r.dataset.chrome=t.layout.chrome;r.dataset.focus=t.layout.focus;\
         r.dataset.typeScale=t.layout.typeScale;\
         for(var k in t.tokens){{if(Object.prototype.hasOwnProperty.call(t.tokens,k)){{\
         r.style.setProperty('--theme-'+k,t.tokens[k]);}}}}\
         window.__MARINER_THEME__=t;}})();"
    );

    Response::builder()
        .status(axum::http::StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )
        .header(header::CACHE_CONTROL, "no-store")
        .body(axum::body::Body::from(script))
        .map_err(|err| ApiError::Internal(format!("build theme boot response: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppState;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::util::ServiceExt;

    async fn app() -> (axum::Router, mariner_core::test_support::TestDb) {
        let db = mariner_core::test_support::test_db().await;
        let state = AppState::new(db.pool.clone(), None);
        (router().with_state(state), db)
    }

    #[tokio::test]
    async fn theme_list_returns_the_builtin_catalog() {
        let (app, _db) = app().await;
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/themes")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body[0]["id"], "mariner-dark");
        assert_eq!(body[0]["name"], "Mariner Dark");
    }

    #[tokio::test]
    async fn boot_script_applies_tokens_and_layout() {
        let (app, _db) = app().await;
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/theme/boot.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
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
        let script = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(script.contains("window.__MARINER_THEME__=t"));
        assert!(script.contains("\"id\":\"mariner-dark\""));
        assert!(script.contains("\"nav\":\"rail\""));
        assert!(script.contains("\"density\":\"comfortable\""));
        assert!(script.contains("--theme-"));
        // Geometry is owned by the layout roles, never the token map.
        assert!(!script.contains("\"spacing\""));
        assert!(!script.contains("\"shell-"));
        assert!(!script.contains("\"content-max\""));
        assert!(!script.contains("\"focus-width\""));
    }
}
