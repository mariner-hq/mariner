//! Settings endpoints — runtime config read/write/reset.
//!
//! All admin-gated. The editable keys are exactly the `EDITABLE_SETTINGS`
//! registry — nothing more, nothing less; values are validated there before
//! anything is persisted.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::{SettingAppliedResponse, SettingsResponse, UpdateSettingRequest};
use axum::extract::{Path, State};
use axum::routing::{get, put};
use axum::{Json, Router};
use mariner_core::services::SettingsService;

/// Routes for `/api/v1/settings`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/settings", get(get_settings))
        .route(
            "/api/v1/settings/:key",
            put(update_setting).delete(reset_setting),
        )
}

/// Full settings snapshot: editable entries (with provenance) + read-only
/// display values. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/settings",
    tag = "settings",
    responses(
        (status = 200, description = "Settings snapshot", body = SettingsResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn get_settings(
    State(service): State<SettingsService>,
    auth: AuthUser,
) -> Result<Json<SettingsResponse>, ApiError> {
    require_admin(&auth)?;
    let snapshot = service.get_all().await;
    Ok(Json(SettingsResponse::from_snapshot(&snapshot)))
}

/// Apply a setting value. Admin only.
#[utoipa::path(
    put,
    path = "/api/v1/settings/{key}",
    tag = "settings",
    params(
        ("key" = String, Path, description = "Dotted setting key, e.g. auth.session_expiry_hours"),
    ),
    request_body = UpdateSettingRequest,
    responses(
        (status = 200, description = "Setting applied", body = SettingAppliedResponse),
        (status = 422, description = "Unknown key or invalid value", body = ErrorBody),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn update_setting(
    State(service): State<SettingsService>,
    auth: AuthUser,
    Path(key): Path<String>,
    Json(req): Json<UpdateSettingRequest>,
) -> Result<Json<SettingAppliedResponse>, ApiError> {
    require_admin(&auth)?;
    let applied = service.set(&key, req.value).await?;
    Ok(Json(SettingAppliedResponse::from_applied(applied)))
}

/// Reset a setting to its file/env/default value. Admin only. Idempotent.
#[utoipa::path(
    delete,
    path = "/api/v1/settings/{key}",
    tag = "settings",
    params(
        ("key" = String, Path, description = "Dotted setting key, e.g. auth.session_expiry_hours"),
    ),
    responses(
        (status = 200, description = "Setting reset — effective value returned", body = SettingAppliedResponse),
        (status = 422, description = "Unknown key", body = ErrorBody),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn reset_setting(
    State(service): State<SettingsService>,
    auth: AuthUser,
    Path(key): Path<String>,
) -> Result<Json<SettingAppliedResponse>, ApiError> {
    require_admin(&auth)?;
    let applied = service.reset(&key).await?;
    Ok(Json(SettingAppliedResponse::from_applied(applied)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::app_setting;
    use mariner_core::config_store::ConfigStore;
    use mariner_core::services::SettingsService;
    use mariner_core::test_support::seed_user;
    use std::collections::HashMap;
    use std::sync::Arc;
    use tower::util::ServiceExt;

    /// A state whose config store is seeded from the real (empty) config so
    /// the settings endpoints operate on a store that survives rebuilds.
    fn state_with_store(
        db: &mariner_core::test_support::TestDb,
    ) -> (crate::AppState, Arc<ConfigStore>) {
        let base = mariner_core::config::Config::default();
        let store = Arc::new(ConfigStore::new(
            base.clone(),
            base.clone(),
            base,
            HashMap::new(),
        ));
        let settings = SettingsService::new(store.clone()).with_write_actor(db.handle.clone());
        let state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_config_management(store.clone(), settings);
        (state, store)
    }

    #[tokio::test]
    async fn settings_require_admin() {
        let db = mariner_core::test_support::test_db().await;
        let (state, _store) = state_with_store(&db);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let standard = seed_user(&db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        for (path, method) in [
            ("/api/v1/settings", "GET"),
            ("/api/v1/settings/server.name", "DELETE"),
        ] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .header("cookie", format!("mariner_session={standard_token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                res.status(),
                StatusCode::FORBIDDEN,
                "{path} must be admin-only"
            );
        }
        let _ = admin;
    }

    #[tokio::test]
    async fn get_settings_lists_every_editable_and_read_only_entry() {
        let db = mariner_core::test_support::test_db().await;
        let (state, _store) = state_with_store(&db);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/settings")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let editable = body["editable"].as_array().unwrap();
        assert_eq!(
            editable.len(),
            mariner_core::config::EDITABLE_SETTINGS.len()
        );
        assert!(editable.iter().all(|e| e["source"] == "default"));
        assert!(body["read_only"].as_array().unwrap().len() >= 8);
    }

    #[tokio::test]
    async fn set_setting_persists_and_survives_store_rebuild() {
        let db = mariner_core::test_support::test_db().await;
        let (state, _store) = state_with_store(&db);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/settings/server.name")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"value":"New Box"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["key"], "server.name");
        assert_eq!(body["value"], "New Box");
        assert_eq!(body["source"], "db");
        assert_eq!(body["applied"], true);

        // Persisted: a fresh store built from the DB sees the override.
        let overrides = app_setting::find_all(&db.pool).await.unwrap();
        assert_eq!(overrides.len(), 1);
        assert_eq!(overrides[0].key, "server.name");
        let mut config = mariner_core::config::Config::default();
        config.apply_db_overrides(&overrides).unwrap();
        assert_eq!(config.server.name, "New Box");
    }

    #[tokio::test]
    async fn set_setting_rejects_unknown_key_and_invalid_value() {
        let db = mariner_core::test_support::test_db().await;
        let (state, _store) = state_with_store(&db);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/settings/nope.missing")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"value":1}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/settings/trickplay.jpeg_quality")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"value":99}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn secret_settings_are_masked_and_report_is_set() {
        let db = mariner_core::test_support::test_db().await;
        let (state, _store) = state_with_store(&db);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);

        // Store a secret.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/settings/subtitles.opensubtitles.api_key")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"value":"sk-secret-value"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let applied = body_json(res).await;
        assert_eq!(
            applied["value"],
            serde_json::Value::Null,
            "set response must not echo the secret"
        );

        // The snapshot reports it set, but never its value.
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/settings")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        let entry = body["editable"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["key"] == "subtitles.opensubtitles.api_key")
            .expect("secret entry present");
        assert_eq!(entry["kind"], "secret");
        assert_eq!(entry["value"], serde_json::Value::Null);
        assert_eq!(entry["is_set"], true);
    }

    #[tokio::test]
    async fn reset_setting_is_idempotent_and_restores_default() {
        let db = mariner_core::test_support::test_db().await;
        let (state, _store) = state_with_store(&db);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);

        // Reset with no override — idempotent, 200, source default.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/settings/server.name")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["source"], "default");
        assert_eq!(body["value"], "Mariner");

        // Set then reset.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/settings/server.name")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"value":"Temp"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/settings/server.name")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["value"], "Mariner");
        let overrides = app_setting::find_all(&db.pool).await.unwrap();
        assert!(overrides.is_empty(), "override row removed");
    }
}
