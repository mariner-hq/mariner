//! Appearance themes — the authenticated catalog, the public boot payload,
//! and the admin import/activate/delete surface.
//!
//! The boot script is public because the login page needs the active theme
//! too. The catalog and every mutation require a session; mutations are
//! admin-only.

use crate::error::ApiError;
use crate::middleware::{require_admin, AuthUser, OptionalAuthUser};
use crate::routes::dto::{SetThemeEngineRequest, ThemeEngineResponse, ThemeSummaryResponse};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use mariner_core::services::ThemeService;
use serde::Deserialize;
use utoipa::ToSchema;

/// Routes for the theme resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/themes", get(list_themes))
        .route("/api/v1/theme/boot.js", get(theme_boot_script))
        .route(
            "/api/v1/admin/themes/import",
            post(import_theme).layer(DefaultBodyLimit::max(96 * 1024)),
        )
        .route(
            "/api/v1/admin/themes/engine",
            get(get_engine).put(set_engine),
        )
        .route("/api/v1/admin/themes/:id/activate", put(activate_theme))
        .route("/api/v1/admin/themes/:id", delete(delete_theme))
}

/// The catalog of available theme packages.
#[utoipa::path(
    get,
    path = "/api/v1/themes",
    tag = "theme",
    responses(
        (status = 200, description = "Available theme packages", body = Vec<ThemeSummaryResponse>),
        (status = 401, description = "Authentication required"),
        (status = 500, description = "Database failure"),
    )
)]
async fn list_themes(
    State(service): State<ThemeService>,
    _auth: AuthUser,
) -> Result<Json<Vec<ThemeSummaryResponse>>, ApiError> {
    let themes = service.list().await?;
    Ok(Json(
        themes
            .into_iter()
            .map(ThemeSummaryResponse::from_summary)
            .collect(),
    ))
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
        (status = 500, description = "Active theme could not be resolved"),
    )
)]
async fn theme_boot_script(
    State(service): State<ThemeService>,
    auth: OptionalAuthUser,
) -> Result<Response, ApiError> {
    // A stalled catalog/profile read must not block first paint. Fall back to
    // the embedded default package; the client applies the same defaults when
    // even this asset fails to load.
    let resolved = tokio::time::timeout(std::time::Duration::from_millis(1500), async {
        let enabled = service.engine_enabled().await?;
        let theme = service
            .active_theme_for_profile(auth.profile.as_ref())
            .await?;
        Ok::<_, mariner_core::services::ThemeError>((theme, enabled))
    })
    .await;
    let (theme, engine_enabled) = match resolved {
        Ok(Ok(resolved)) => resolved,
        Ok(Err(err)) => {
            tracing::warn!(%err, "theme boot resolution failed; serving the built-in default");
            (service.builtin_default()?, true)
        }
        Err(_) => {
            tracing::warn!("theme boot resolution timed out; serving the built-in default");
            (service.builtin_default()?, true)
        }
    };
    let payload = serde_json::to_string(&theme)
        .map_err(|err| ApiError::Internal(format!("serialize active theme: {err}")))?
        // JSON is valid JS since ES2019, but escaping these two separators keeps
        // the payload safe for older parsers too.
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");

    // Keep the generated script dependency-free and idempotent: set every
    // token, stamp the layout roles, expose the manifest, nothing else. The
    // `typeScale` dataset key maps to `data-type-scale`.
    let script = format!(
        "(function(){{var t={payload};var r=document.documentElement;\
         r.dataset.theme=t.id;r.dataset.colorScheme=t.tokens['color-scheme']||'dark';\
         r.style.colorScheme=t.tokens['color-scheme']||'dark';\
         r.dataset.nav=t.layout.nav;r.dataset.navSet=t.layout.navSet;\
         r.dataset.targets=t.layout.targets;\
         r.dataset.density=t.layout.density;\
         r.dataset.content=t.layout.content;r.dataset.hero=t.layout.hero;\
         r.dataset.cards=t.layout.cards;r.dataset.motion=t.layout.motion;\
         r.dataset.chrome=t.layout.chrome;r.dataset.focus=t.layout.focus;\
         r.dataset.typeScale=t.layout.typeScale;\
         for(var k in t.tokens){{if(Object.prototype.hasOwnProperty.call(t.tokens,k)){{\
         r.style.setProperty('--theme-'+k,t.tokens[k]);}}}}\
         var p=document.getElementById('theme-power-css');\
         if(t.css){{if(!p){{p=document.createElement('style');p.id='theme-power-css';document.head.appendChild(p);}}p.textContent=t.css;}}\
         else if(p){{p.remove();}}\
         window.__MARINER_THEME_ENGINE__={engine_enabled};\
         window.__MARINER_THEME__=t;}})();"
    );

    Response::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::VARY, "Cookie")
        .body(axum::body::Body::from(script))
        .map_err(|err| ApiError::Internal(format!("build theme boot response: {err}")))
}

/// Read the theming-engine kill switch.
#[utoipa::path(
    get,
    path = "/api/v1/admin/themes/engine",
    tag = "theme",
    responses(
        (status = 200, description = "Engine state", body = ThemeEngineResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 500, description = "Database failure"),
    )
)]
async fn get_engine(
    State(service): State<ThemeService>,
    auth: AuthUser,
) -> Result<Json<ThemeEngineResponse>, ApiError> {
    require_admin(&auth)?;
    Ok(Json(ThemeEngineResponse {
        enabled: service.engine_enabled().await?,
    }))
}

/// Toggle the theming-engine kill switch.
#[utoipa::path(
    put,
    path = "/api/v1/admin/themes/engine",
    tag = "theme",
    request_body = SetThemeEngineRequest,
    responses(
        (status = 200, description = "Engine state", body = ThemeEngineResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 500, description = "Database failure"),
        (status = 503, description = "Theme writes unavailable"),
    )
)]
async fn set_engine(
    State(service): State<ThemeService>,
    auth: AuthUser,
    Json(req): Json<SetThemeEngineRequest>,
) -> Result<Json<ThemeEngineResponse>, ApiError> {
    require_admin(&auth)?;
    service.set_engine_enabled(req.enabled).await?;
    Ok(Json(ThemeEngineResponse {
        enabled: req.enabled,
    }))
}

/// A complete theme manifest submitted by the admin.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ImportThemeRequest {
    /// The schema-1 manifest; validation happens server-side.
    pub manifest: mariner_core::services::ThemeManifest,
}

/// Import (or replace) an uploaded theme package.
#[utoipa::path(
    post,
    path = "/api/v1/admin/themes/import",
    tag = "theme",
    request_body = ImportThemeRequest,
    responses(
        (status = 200, description = "Theme imported", body = ThemeSummaryResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 409, description = "Reserved built-in id"),
        (status = 422, description = "Invalid manifest"),
        (status = 500, description = "Database failure"),
        (status = 503, description = "Theme writes unavailable"),
    )
)]
async fn import_theme(
    State(service): State<ThemeService>,
    auth: AuthUser,
    Json(req): Json<ImportThemeRequest>,
) -> Result<Json<ThemeSummaryResponse>, ApiError> {
    require_admin(&auth)?;
    let raw = serde_json::to_string(&req.manifest).map_err(|err| {
        ApiError::BadRequest(format!("theme manifest is not serializable: {err}"))
    })?;
    let summary = service.import(&raw).await?;
    Ok(Json(ThemeSummaryResponse::from_summary(summary)))
}

/// Activate one package server-wide.
#[utoipa::path(
    put,
    path = "/api/v1/admin/themes/{id}/activate",
    tag = "theme",
    responses(
        (status = 204, description = "Theme activated"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Unknown theme"),
        (status = 422, description = "Theme cannot be resolved"),
        (status = 500, description = "Database failure"),
        (status = 503, description = "Theme writes unavailable"),
    )
)]
async fn activate_theme(
    State(service): State<ThemeService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    service.activate(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Delete an uploaded package (built-ins and the active package are refused).
#[utoipa::path(
    delete,
    path = "/api/v1/admin/themes/{id}",
    tag = "theme",
    responses(
        (status = 204, description = "Theme deleted"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Unknown theme"),
        (status = 409, description = "Built-in, active, or extended-by-another theme"),
        (status = 500, description = "Database failure"),
        (status = 503, description = "Theme writes unavailable"),
    )
)]
async fn delete_theme(
    State(service): State<ThemeService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    service.delete(&id).await?;
    Ok(StatusCode::NO_CONTENT)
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

    async fn admin_app() -> (axum::Router, String, mariner_core::test_support::TestDb) {
        let (state, token, db) = crate::test_helpers::authenticated_test_state().await;
        (router().with_state(state), token, db)
    }

    fn cookie(token: &str) -> String {
        format!("mariner_session={token}")
    }

    const CUSTOM_MANIFEST: &str = r##"{
        "schema": 1,
        "id": "custom",
        "name": "Custom",
        "tokens": {"surface": "#000"},
        "layout": {
            "nav": "top",
            "density": "compact",
            "content": "boxed",
            "hero": "none",
            "cards": "landscape",
            "motion": "reduced",
            "chrome": "flat",
            "focus": "bold",
            "typeScale": "large"
        }
    }"##;

    fn import_body() -> String {
        format!(r#"{{"manifest":{CUSTOM_MANIFEST}}}"#)
    }

    #[tokio::test]
    async fn theme_list_requires_a_session() {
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
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn theme_list_returns_the_builtin_catalog() {
        let (state, admin_token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/themes")
                    .header("cookie", cookie(&admin_token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body[0]["id"], "mariner-dark");
        assert_eq!(body[0]["source"], "builtin");
        assert_eq!(body[0]["active"], true);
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
        for key in [
            "theme",
            "colorScheme",
            "nav",
            "navSet",
            "targets",
            "density",
            "content",
            "hero",
            "cards",
            "motion",
            "chrome",
            "focus",
            "typeScale",
        ] {
            assert!(
                script.contains(&format!("r.dataset.{key}=")),
                "boot script must stamp r.dataset.{key}"
            );
        }
        assert!(script.contains("r.style.colorScheme=t.tokens['color-scheme']"));
        assert!(script.contains("window.__MARINER_THEME_ENGINE__=true"));
        assert!(script.contains("theme-power-css"));
        assert!(script.contains("\"id\":\"mariner-dark\""));
        assert!(script.contains("\"nav\":\"rail\""));
        assert!(script.contains("\"navSet\":\"full\""));
        assert!(script.contains("\"density\":\"comfortable\""));
        assert!(script.contains("--theme-"));
        // Geometry is owned by the layout roles, never the token map.
        assert!(!script.contains("\"spacing\""));
        assert!(!script.contains("\"shell-"));
        assert!(!script.contains("\"content-max\""));
        assert!(!script.contains("\"focus-width\""));
    }

    #[tokio::test]
    async fn boot_script_uses_the_persona_pack() {
        let (state, _admin_token, _db) = crate::test_helpers::authenticated_test_state().await;
        let (kid, _profile) = state
            .user_service
            .create_user_with_profile(mariner_core::services::CreateUserParams {
                username: "kid".to_owned(),
                password: "password".to_owned(),
                display_name: None,
                is_admin: false,
                kind: mariner_core::ProfileKind::Kid,
                avatar_key: None,
            })
            .await
            .expect("create kid");
        let token = state
            .auth_service
            .create_session(kid.id)
            .await
            .expect("kid session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/theme/boot.js")
                    .header("cookie", cookie(&token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let script = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(script.contains("\"id\":\"kid\""));
        assert!(script.contains("\"nav\":\"bottom\""));
        assert!(script.contains("\"navSet\":\"kid\""));
        assert!(script.contains("\"showRatingText\":false"));
    }

    #[tokio::test]
    async fn admin_can_import_activate_and_delete() {
        let (app, token, _db) = admin_app().await;

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/themes/import")
                    .header("cookie", cookie(&token))
                    .header("content-type", "application/json")
                    .body(Body::from(import_body()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["id"], "custom");
        assert_eq!(body["source"], "upload");

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/admin/themes/custom/activate")
                    .header("cookie", cookie(&token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/theme/boot.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let script = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(script.contains("\"id\":\"custom\""));
        assert!(script.contains("\"nav\":\"top\""));

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/admin/themes/mariner-dark/activate")
                    .header("cookie", cookie(&token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/admin/themes/custom")
                    .header("cookie", cookie(&token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn active_and_builtin_themes_cannot_be_deleted() {
        let (app, token, _db) = admin_app().await;

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/admin/themes/mariner-dark")
                    .header("cookie", cookie(&token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CONFLICT);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/admin/themes/custom")
                    .header("cookie", cookie(&token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        // Unknown is a 404; the active case is exercised by the service test.
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn user_can_select_and_clear_own_theme() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = crate::create_router(state, Vec::new());

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/me/theme")
                    .header("cookie", cookie(&token))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"theme_id":"mariner-light"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["theme_id"], "mariner-light");

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/theme/boot.js")
                    .header("cookie", cookie(&token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let script = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(script.contains("\"id\":\"mariner-light\""));

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/me/theme")
                    .header("cookie", cookie(&token))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"theme_id":null}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(body["theme_id"].is_null());

        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/me/theme")
                    .header("cookie", cookie(&token))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"theme_id":"does-not-exist"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn non_admins_cannot_import() {
        let (state, _admin_token, db) = crate::test_helpers::authenticated_test_state().await;
        let standard = mariner_core::test_support::seed_user(&db.handle, "viewer", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/themes/import")
                    .header("cookie", cookie(&standard_token))
                    .header("content-type", "application/json")
                    .body(Body::from(import_body()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/admin/themes/mariner-light/activate")
                    .header("cookie", cookie(&standard_token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/admin/themes/custom")
                    .header("cookie", cookie(&standard_token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn activating_an_unknown_theme_is_404() {
        let (app, token, _db) = admin_app().await;
        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/admin/themes/missing/activate")
                    .header("cookie", cookie(&token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn admin_can_toggle_the_engine_kill_switch() {
        let (app, token, _db) = admin_app().await;

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/admin/themes/engine")
                    .header("cookie", cookie(&token))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"enabled":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/themes/engine")
                    .header("cookie", cookie(&token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["enabled"], false);

        // Boot still paints (the built-in default), ignoring the catalog.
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
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let script = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(script.contains("\"id\":\"mariner-dark\""));
    }

    #[tokio::test]
    async fn disabled_engine_ignores_a_profile_theme_override() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = crate::create_router(state, Vec::new());

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/me/theme")
                    .header("cookie", cookie(&token))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"theme_id":"mariner-light"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/admin/themes/engine")
                    .header("cookie", cookie(&token))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"enabled":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/theme/boot.js")
                    .header("cookie", cookie(&token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let script = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(script.contains("\"id\":\"mariner-dark\""));
        assert!(!script.contains("\"id\":\"mariner-light\""));
        assert!(script.contains("window.__MARINER_THEME_ENGINE__=false"));
    }

    #[tokio::test]
    async fn non_admins_cannot_toggle_the_kill_switch() {
        let (state, _admin_token, db) = crate::test_helpers::authenticated_test_state().await;
        let standard = mariner_core::test_support::seed_user(&db.handle, "viewer2", false).await;
        let token = state
            .auth_service
            .create_session(standard.id)
            .await
            .expect("create session");
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/admin/themes/engine")
                    .header("cookie", cookie(&token))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"enabled":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn power_css_is_sanitized_and_scoped_in_the_boot_payload() {
        let (app, token, _db) = admin_app().await;
        let body = r##"{"manifest":{"schema":1,"id":"css-theme","name":"CSS Theme","css":"body { color: #fff; background: #000 }"}}"##;
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/themes/import")
                    .header("cookie", cookie(&token))
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/admin/themes/css-theme/activate")
                    .header("cookie", cookie(&token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/theme/boot.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let script = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(script.contains("html[data-theme="));
        assert!(script.contains("color:#fff;background:#000;"));
        assert!(script.contains("theme-power-css"));
    }

    #[tokio::test]
    async fn import_accepts_a_minimal_manifest() {
        let (app, token, _db) = admin_app().await;
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/themes/import")
                    .header("cookie", cookie(&token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r##"{"manifest":{"schema":1,"id":"minimal","name":"Minimal","tokens":{"surface":"#000"}}}"##,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["id"], "minimal");
    }

    #[tokio::test]
    async fn invalid_manifest_is_rejected() {
        let (app, token, _db) = admin_app().await;
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/themes/import")
                    .header("cookie", cookie(&token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"manifest":{"schema":1,"id":"bad","name":"Bad","tokens":{"background":"url(evil)"}}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
}
