//! Session management endpoints — the admin device list and revoke surface,
//! thin routes over `AuthService`.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::PageResponse;
use crate::routes::dto::SessionResponse;
use crate::routes::pagination::PaginationParams;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Json, Router};
use mariner_core::events::EventBus;
use mariner_core::services::AuthService;

/// Routes for `/api/v1/sessions`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/sessions",
            get(list_sessions).delete(revoke_all_sessions),
        )
        .route("/api/v1/sessions/:id", delete(revoke_session))
        .route("/api/v1/sessions/page", get(list_sessions_page))
}

/// List every session (expired included) with its owning user. Admin only.
///
/// The caller's own session is flagged `is_current` so the UI can badge
/// "this device" and warn before self-revoking.
#[utoipa::path(
    get,
    path = "/api/v1/sessions",
    tag = "sessions",
    responses(
        (status = 200, description = "All sessions with owning user", body = [SessionResponse]),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn list_sessions(
    State(service): State<AuthService>,
    auth: AuthUser,
) -> Result<Json<Vec<SessionResponse>>, ApiError> {
    admin_sessions(&service, auth, mariner_core::PageWindow::LEGACY_ALL)
        .await
        .map(Json)
}

/// One page of sessions with owning users. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/sessions/page",
    tag = "sessions",
    params(PaginationParams),
    responses(
        (status = 200, description = "All sessions with owning user", body = PageResponse<SessionResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn list_sessions_page(
    State(service): State<AuthService>,
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PageResponse<SessionResponse>>, ApiError> {
    let page = mariner_core::PageWindow::from(params);
    let rows = admin_sessions(&service, auth, page).await?;
    Ok(Json(PageResponse::from_rows(rows, page)))
}

async fn admin_sessions(
    service: &AuthService,
    auth: AuthUser,
    page: mariner_core::PageWindow,
) -> Result<Vec<SessionResponse>, ApiError> {
    require_admin(&auth)?;

    let sessions = service.list_sessions(page).await?;
    let current_session_id = auth.session_id;
    Ok(sessions
        .iter()
        .map(|s| SessionResponse::from_session(s, &current_session_id))
        .collect())
}

/// Revoke every session except the caller's own — the settings page's
/// "end all other sessions" action. Admin only.
#[utoipa::path(
    delete,
    path = "/api/v1/sessions",
    tag = "sessions",
    responses(
        (status = 204, description = "All other sessions revoked"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn revoke_all_sessions(
    State(service): State<AuthService>,
    State(bus): State<EventBus>,
    auth: AuthUser,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    let revoked = service
        .revoke_all_sessions_except(&auth.session_token)
        .await?;
    tracing::info!(revoked, "revoked every other session");
    // Payload-minimal on purpose: the public SSE stream must not leak who was revoked.
    bus.publish(&mariner_core::events::SessionRevoked {}).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Revoke a session by its opaque id — the next request using its token is
/// rejected. Admin only. The bearer token itself never crosses the wire.
///
/// Revoking an already-expired session is an idempotent no-op; an unknown
/// id is a 404.
#[utoipa::path(
    delete,
    path = "/api/v1/sessions/{id}",
    tag = "sessions",
    params(
        ("id" = String, Path, description = "Opaque session id from the device list"),
    ),
    responses(
        (status = 204, description = "Session revoked"),
        (status = 404, description = "Session not found", body = ErrorBody),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn revoke_session(
    State(service): State<AuthService>,
    State(bus): State<EventBus>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    service
        .revoke_session_by_id(mariner_core::SessionId::parse_str(&id)?)
        .await?;
    bus.publish(&mariner_core::events::SessionRevoked {}).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::test_support::seed_user;
    use tower::util::ServiceExt;

    #[tokio::test]
    async fn list_sessions_is_admin_only_and_marks_current() {
        let (state, token, _db) = authenticated_test_state().await;
        let standard = seed_user(&_db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/sessions")
                    .header("cookie", format!("mariner_session={standard_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/sessions")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let sessions = body.as_array().unwrap();
        assert_eq!(sessions.len(), 2);
        let mine = sessions
            .iter()
            .find(|s| s["is_current"].as_bool() == Some(true))
            .expect("own session is flagged current");
        assert_eq!(mine["username"], "admin");
        assert!(
            mine["id"].as_str().is_some(),
            "session carries an opaque id for revocation"
        );
        assert!(
            mine.get("token").is_none(),
            "the raw bearer token must never be serialized"
        );
    }

    #[tokio::test]
    async fn revoke_session_kills_it_immediately() {
        let (state, token, db) = authenticated_test_state().await;
        let app = router().with_state(state);

        // The revoke key is the opaque id, not the bearer token.
        let session = mariner_core::models::session::find_by_token(&db.pool, &token)
            .await
            .expect("find session")
            .expect("session exists");
        let id = session.id.to_string();

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/sessions/{id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/sessions")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn revoke_all_sessions_keeps_the_callers_own_session() {
        let (state, token, db) = authenticated_test_state().await;
        let standard = seed_user(&db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/sessions")
                    .header("cookie", format!("mariner_session={token}"))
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
                    .uri("/api/v1/sessions")
                    .header("cookie", format!("mariner_session={standard_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        // …while the caller's own session survives the mass sign-out.
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/sessions")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(
            body.as_array().unwrap().len(),
            1,
            "only the caller's session remains"
        );
    }

    #[tokio::test]
    async fn revoke_all_sessions_requires_admin() {
        let (state, _token, db) = authenticated_test_state().await;
        let standard = seed_user(&db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/sessions")
                    .header("cookie", format!("mariner_session={standard_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn revoke_missing_session_returns_404() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/sessions/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = body_json(res).await;
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn revoke_session_publishes_session_revoked() {
        use mariner_core::events::{DomainEvent, EventBus, EventSubscriber};
        use std::sync::{Arc, Mutex};

        #[derive(Default, Clone)]
        struct Capture {
            names: Arc<Mutex<Vec<String>>>,
        }
        #[async_trait::async_trait]
        impl EventSubscriber for Capture {
            fn interested_in(&self, event: &dyn DomainEvent) -> bool {
                event.event_name() == "session.revoked"
            }
            async fn handle(&self, event: &dyn DomainEvent) {
                self.names
                    .lock()
                    .unwrap()
                    .push(event.event_name().to_owned());
            }
        }

        let (state, token, db) = authenticated_test_state().await;
        let session = mariner_core::models::session::find_by_token(&db.pool, &token)
            .await
            .expect("find session")
            .expect("session exists");
        let id = session.id.to_string();
        let capture = Capture::default();
        let mut bus = EventBus::new();
        bus.subscribe(capture.clone());
        let mut state = state;
        state.events = bus;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/sessions/{id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            capture.names.lock().unwrap().len(),
            1,
            "session.revoked published on revoke"
        );
    }
}
