//! Appearance themes — the public catalog/boot payload and the admin
//! import/activate/delete surface.
//!
//! The boot script is public because the login page needs the active theme
//! too. Mutations are admin-only.

use crate::error::ApiError;
use crate::middleware::{require_admin, AuthUser, OptionalAuthUser};
use crate::routes::dto::ThemeSummaryResponse;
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
            post(import_theme).layer(DefaultBodyLimit::max(64 * 1024)),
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
        (status = 500, description = "Database failure"),
    )
)]
async fn list_themes(
    State(service): State<ThemeService>,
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
    let theme = service
        .active_theme_for_profile(auth.profile.as_ref())
        .await?;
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
         r.dataset.nav=t.layout.nav;r.dataset.navSet=t.layout.navSet;\
         r.dataset.targets=t.layout.targets;\
         r.dataset.density=t.layout.density;\
         r.dataset.content=t.layout.content;r.dataset.hero=t.layout.hero;\
         r.dataset.cards=t.layout.cards;r.dataset.motion=t.layout.motion;\
         r.dataset.chrome=t.layout.chrome;r.dataset.focus=t.layout.focus;\
         r.dataset.typeScale=t.layout.typeScale;\
         for(var k in t.tokens){{if(Object.prototype.hasOwnProperty.call(t.tokens,k)){{\
         r.style.setProperty('--theme-'+k,t.tokens[k]);}}}}\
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

/// A complete theme manifest submitted by the admin.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ImportThemeRequest {
    /// The schema-1 manifest; validation happens server-side.
    pub manifest: serde_json::Value,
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
