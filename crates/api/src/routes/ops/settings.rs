//! Settings endpoints — runtime config read/write/reset, all admin-gated.
//!
//! The editable keys are exactly the `EDITABLE_SETTINGS` registry and are
//! validated there before anything is persisted.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::{
    ProviderCredentialValidationResponse, SettingAppliedResponse, SettingsResponse,
    UpdateSettingRequest, ValidateProviderCredentialRequest,
};
use axum::extract::{Path, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use mariner_core::services::{ProviderCredential, SettingsService};

/// Routes for `/api/v1/settings`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/settings", get(get_settings))
        .route(
            "/api/v1/settings/:key",
            put(update_setting).delete(reset_setting),
        )
        .route(
            "/api/v1/settings/providers/:provider/validate",
            post(validate_provider_credential),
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
        (status = 422, description = "Unknown key, invalid value, or rejected provider credential", body = ErrorBody),
        (status = 429, description = "Too many provider credential writes", body = ErrorBody),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn update_setting(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(key): Path<String>,
    Json(req): Json<UpdateSettingRequest>,
) -> Result<Json<SettingAppliedResponse>, ApiError> {
    require_admin(&auth)?;
    if ProviderCredential::from_setting_key(&key).is_some()
        && let Err(retry_after) = state
            .provider_validation_rate_limiter
            .check(auth.id().as_str())
    {
        return Err(ApiError::TooManyRequests(format!(
            "too many credential checks - retry in {retry_after}s"
        )));
    }
    let applied = state.settings_service.set(&key, req.value).await?;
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

/// Test a provider credential without saving it. Admin only and rate-limited.
/// Valid credentials return 200 `valid`, a transient failure returns 200
/// `unverified` (logged), and a rejected credential returns 422.
#[utoipa::path(
    post,
    path = "/api/v1/settings/providers/{provider}/validate",
    tag = "settings",
    params(
        ("provider" = String, Path, description = "Keyed provider name: tmdb or tvdb"),
    ),
    request_body = ValidateProviderCredentialRequest,
    responses(
        (status = 200, description = "Credential check outcome", body = ProviderCredentialValidationResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 422, description = "Unknown provider or rejected credential", body = ErrorBody),
        (status = 429, description = "Too many credential checks", body = ErrorBody),
    )
)]
async fn validate_provider_credential(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(provider): Path<String>,
    Json(req): Json<ValidateProviderCredentialRequest>,
) -> Result<Json<ProviderCredentialValidationResponse>, ApiError> {
    require_admin(&auth)?;
    if let Err(retry_after) = state
        .provider_validation_rate_limiter
        .check(auth.id().as_str())
    {
        return Err(ApiError::TooManyRequests(format!(
            "too many credential checks - retry in {retry_after}s"
        )));
    }
    let status = state
        .settings_service
        .validate_provider_credential(&provider, &req.key)
        .await?;
    Ok(Json(ProviderCredentialValidationResponse::from_status(
        status,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::app_setting;
    use mariner_core::config_store::ConfigStore;
    use mariner_core::services::{
        CredentialCheck, ProviderCredential, ProviderCredentialValidator, SettingsService,
    };
    use mariner_core::test_support::seed_user;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use tower::util::ServiceExt;

    struct ScriptedValidator {
        result: CredentialCheck,
        calls: Mutex<Vec<(ProviderCredential, String)>>,
    }

    impl ScriptedValidator {
        fn new(result: CredentialCheck) -> Self {
            Self {
                result,
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait::async_trait]
    impl ProviderCredentialValidator for ScriptedValidator {
        async fn validate(&self, provider: ProviderCredential, key: &str) -> CredentialCheck {
            self.calls.lock().unwrap().push((provider, key.to_owned()));
            self.result.clone()
        }
    }

    /// A state whose config store is seeded from the real (empty) config so
    /// the settings endpoints operate on a store that survives rebuilds.
    fn state_with_store(
        db: &mariner_core::test_support::TestDb,
    ) -> (crate::AppState, Arc<ConfigStore>) {
        state_with_validator(db, None)
    }

    fn state_with_validator(
        db: &mariner_core::test_support::TestDb,
        validator: Option<Arc<dyn ProviderCredentialValidator>>,
    ) -> (crate::AppState, Arc<ConfigStore>) {
        let base = mariner_core::config::Config::default();
        let store = Arc::new(ConfigStore::new(
            base.clone(),
            base.clone(),
            base,
            HashMap::new(),
        ));
        let credential_state = Arc::new(mariner_core::services::ProviderCredentialState::new());
        let mut settings = SettingsService::new(store.clone())
            .with_write_actor(db.handle.clone())
            .with_credential_state(credential_state);
        if let Some(validator) = validator {
            settings = settings.with_credential_validator(validator);
        }
        let state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_config_management(store.clone(), settings);
        (state, store)
    }

    async fn admin_state_with_validator(
        db: &mariner_core::test_support::TestDb,
        validator: Arc<dyn ProviderCredentialValidator>,
    ) -> (crate::AppState, String) {
        let (state, _store) = state_with_validator(db, Some(validator));
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        (state, token)
    }

    fn validate_request(token: Option<&str>, provider: &str, key: &str) -> Request<Body> {
        let mut builder = Request::builder()
            .method("POST")
            .uri(format!("/api/v1/settings/providers/{provider}/validate"))
            .header("content-type", "application/json");
        if let Some(token) = token {
            builder = builder.header("cookie", format!("mariner_session={token}"));
        }
        builder
            .body(Body::from(serde_json::json!({ "key": key }).to_string()))
            .unwrap()
    }

    fn put_setting_request(token: &str, key: &str, value: &str) -> Request<Body> {
        Request::builder()
            .method("PUT")
            .uri(format!("/api/v1/settings/{key}"))
            .header("content-type", "application/json")
            .header("cookie", format!("mariner_session={token}"))
            .body(Body::from(
                serde_json::json!({ "value": value }).to_string(),
            ))
            .unwrap()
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
        assert_eq!(body["provider_gateway_pending"], false);
        assert!(body.get("provider_gateway_error").is_none());
        assert!(body["read_only"].as_array().unwrap().len() >= 8);
        for key in [
            "providers.tmdb.key",
            "providers.tmdb.enabled",
            "providers.tvdb.key",
            "providers.tvdb.enabled",
            "providers.tvmaze.enabled",
        ] {
            let entry = editable
                .iter()
                .find(|e| e["key"].as_str() == Some(key))
                .unwrap_or_else(|| panic!("missing editable setting {key}"));
            assert_eq!(
                entry["restart_required"], false,
                "{key} must apply without a restart"
            );
        }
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

    #[tokio::test]
    async fn validate_provider_credential_requires_admin() {
        let db = mariner_core::test_support::test_db().await;
        let (state, _store) = state_with_store(&db);
        let standard = seed_user(&db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(validate_request(None, "tmdb", "key"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let res = app
            .oneshot(validate_request(Some(&standard_token), "tmdb", "key"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn validate_provider_credential_returns_valid_invalid_and_unverified() {
        let db = mariner_core::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Valid));
        let (state, token) = admin_state_with_validator(&db, validator.clone()).await;
        let app = router().with_state(state);

        let res = app
            .oneshot(validate_request(Some(&token), "tmdb", "good-key"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["status"], "valid");
        assert_eq!(
            validator.calls.lock().unwrap().as_slice(),
            &[(ProviderCredential::Tmdb, "good-key".to_owned())]
        );

        let db = mariner_core::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Invalid {
            detail: "TMDb authentication failed".into(),
        }));
        let (state, token) = admin_state_with_validator(&db, validator).await;
        let app = router().with_state(state);
        let res = app
            .oneshot(validate_request(Some(&token), "tmdb", "bad-key"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_json(res).await;
        assert_eq!(body["code"], "invalid_credentials");
        assert!(
            body["message"]
                .as_str()
                .unwrap()
                .contains("authentication failed")
        );

        let db = mariner_core::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Unverified {
            detail: "provider timeout".into(),
        }));
        let (state, token) = admin_state_with_validator(&db, validator).await;
        let app = router().with_state(state);
        let res = app
            .oneshot(validate_request(Some(&token), "tvdb", "some-key"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["status"], "unverified");
    }

    #[tokio::test]
    async fn validate_provider_credential_is_rate_limited() {
        let db = mariner_core::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Valid));
        let (state, token) = admin_state_with_validator(&db, validator).await;
        let state = state.with_provider_validation_rate_limiter(Arc::new(
            crate::middleware::RateLimiter::new(std::time::Duration::from_secs(60), 2),
        ));
        let app = router().with_state(state);

        for _ in 0..2 {
            let res = app
                .clone()
                .oneshot(validate_request(Some(&token), "tmdb", "good-key"))
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
        }
        let res = app
            .oneshot(validate_request(Some(&token), "tmdb", "good-key"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
        let body = body_json(res).await;
        assert_eq!(body["code"], "too_many_requests");
    }

    #[tokio::test]
    async fn saving_provider_key_rejects_invalid_and_stores_unverified() {
        let db = mariner_core::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Invalid {
            detail: "TMDb authentication failed".into(),
        }));
        let (state, token) = admin_state_with_validator(&db, validator).await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(put_setting_request(&token, "providers.tmdb.key", "bad-key"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_json(res).await;
        assert_eq!(body["code"], "invalid_credentials");
        assert!(
            app_setting::find_all(&db.pool).await.unwrap().is_empty(),
            "rejected key must not be stored"
        );

        let db = mariner_core::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Unverified {
            detail: "provider timeout".into(),
        }));
        let (state, token) = admin_state_with_validator(&db, validator).await;
        let app = router().with_state(state);
        let res = app
            .clone()
            .oneshot(put_setting_request(
                &token,
                "providers.tvdb.key",
                "tvdb-key",
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["value"], serde_json::Value::Null);
        assert_eq!(body["restart_required"], false);
        let overrides = app_setting::find_all(&db.pool).await.unwrap();
        assert_eq!(overrides.len(), 1);
        assert_eq!(overrides[0].key, "providers.tvdb.key");
    }

    #[tokio::test]
    async fn provider_key_updates_are_rate_limited() {
        let db = mariner_core::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Valid));
        let (state, token) = admin_state_with_validator(&db, validator).await;
        let state = state.with_provider_validation_rate_limiter(Arc::new(
            crate::middleware::RateLimiter::new(std::time::Duration::from_secs(60), 1),
        ));
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(put_setting_request(
                &token,
                "providers.tmdb.key",
                "good-key",
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .oneshot(put_setting_request(
                &token,
                "providers.tmdb.key",
                "another-key",
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
        let body = body_json(res).await;
        assert_eq!(body["code"], "too_many_requests");
    }

    #[tokio::test]
    async fn settings_report_unverified_provider_status() {
        let db = mariner_core::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Unverified {
            detail: "timeout with secret key".to_owned(),
        }));
        let (state, token) = admin_state_with_validator(&db, validator).await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(put_setting_request(
                &token,
                "providers.tmdb.key",
                "soft-key",
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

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
        let entry = body["editable"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["key"] == "providers.tmdb.key")
            .expect("provider key entry");
        assert_eq!(entry["is_set"], true);
        assert_eq!(entry["value"], serde_json::Value::Null);
        assert_eq!(entry["credential_status"], "unverified");
    }

    #[tokio::test]
    async fn settings_report_rejected_credential_and_gateway_status() {
        use mariner_core::services::{
            CredentialCheck, ProviderCredential, ProviderCredentialState,
        };
        let db = mariner_core::test_support::test_db().await;
        let mut base = mariner_core::config::Config::default();
        base.providers
            .set_provider_key("tmdb", Some("bad-boot-key".to_owned()));
        let store = Arc::new(ConfigStore::new(
            base.clone(),
            base.clone(),
            base,
            HashMap::new(),
        ));
        let credential_state = Arc::new(ProviderCredentialState::new());
        credential_state.record(
            ProviderCredential::Tmdb,
            "bad-boot-key",
            &CredentialCheck::Invalid {
                detail: "provider rejected it".to_owned(),
            },
        );
        let settings = SettingsService::new(store.clone())
            .with_write_actor(db.handle.clone())
            .with_credential_state(credential_state.clone());
        let state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_config_management(store, settings);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);
        let request = |token: &str| {
            Request::builder()
                .uri("/api/v1/settings")
                .header("cookie", format!("mariner_session={token}"))
                .body(Body::empty())
                .unwrap()
        };

        credential_state.begin_rebuild();
        let res = app.clone().oneshot(request(&token)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["provider_gateway_pending"], true);
        let entry = body["editable"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["key"] == "providers.tmdb.key")
            .expect("provider key entry");
        assert_eq!(entry["credential_status"], "rejected");
        assert_eq!(entry["is_set"], true);

        credential_state.finish_rebuild(Some(
            "Provider configuration for tmdb was rejected; the previous provider gateway remains active."
                .to_owned(),
        ));
        let res = app.oneshot(request(&token)).await.unwrap();
        let body = body_json(res).await;
        assert_eq!(body["provider_gateway_pending"], false);
        assert!(
            body["provider_gateway_error"]
                .as_str()
                .unwrap()
                .contains("tmdb")
        );
        assert!(!body.to_string().contains("bad-boot-key"));
    }

    #[tokio::test]
    async fn provider_key_length_boundary_is_inclusive() {
        let db = mariner_core::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Valid));
        let (state, token) = admin_state_with_validator(&db, validator).await;
        let app = router().with_state(state);
        let exact = "k".repeat(mariner_core::config::MAX_PROVIDER_KEY_BYTES);

        let res = app
            .clone()
            .oneshot(put_setting_request(&token, "providers.tmdb.key", &exact))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(validate_request(Some(&token), "tmdb", &exact))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["status"], "valid");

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
            .find(|entry| entry["key"] == "providers.tmdb.key")
            .expect("provider key entry");
        assert_eq!(entry["credential_status"], "valid");
    }

    #[tokio::test]
    async fn provider_key_length_is_bounded() {
        let db = mariner_core::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Valid));
        let (state, token) = admin_state_with_validator(&db, validator).await;
        let app = router().with_state(state);
        let overlong = "k".repeat(mariner_core::config::MAX_PROVIDER_KEY_BYTES + 1);

        let res = app
            .clone()
            .oneshot(put_setting_request(&token, "providers.tmdb.key", &overlong))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            app_setting::find_all(&db.pool).await.unwrap().is_empty(),
            "an overlong key must not be stored"
        );

        let res = app
            .oneshot(validate_request(Some(&token), "tmdb", &overlong))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
}
