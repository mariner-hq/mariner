//! Identity routes: login and the current user.

use crate::auth::AuthenticatedUser;
use crate::dto::{AuthenticateUserByName, AuthenticationResult, UserDto};
use crate::error::AdapterError;
use crate::mapping::user_dto;
use crate::state::JellyfinState;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};

pub(crate) fn router() -> Router<JellyfinState> {
    Router::new()
        .route("/Users/AuthenticateByName", post(authenticate_by_name))
        .route("/Users/Me", get(current_user))
}

/// Verify credentials against Mariner's user service and mint a Mariner
/// session token, returned as the Jellyfin `AccessToken`.
///
/// This is the same credential store and the same session lifecycle as the
/// native `/api/v1/auth/login` route — the adapter adds no password handling
/// and no separate token type.
async fn authenticate_by_name(
    State(state): State<JellyfinState>,
    Json(request): Json<AuthenticateUserByName>,
) -> Result<Json<AuthenticationResult>, AdapterError> {
    let user = state
        .users
        .verify_credentials(&request.username, &request.password)
        .await?;
    let token = state.auth.create_session(user.id.clone()).await?;

    tracing::info!(user_id = %user.id, "jellyfin-compatible login");

    Ok(Json(AuthenticationResult {
        user: user_dto(&user, &state.server_id),
        access_token: token,
        server_id: state.server_id.to_string(),
    }))
}

/// The authenticated account.
async fn current_user(
    State(state): State<JellyfinState>,
    auth: AuthenticatedUser,
) -> Result<Json<UserDto>, AdapterError> {
    Ok(Json(user_dto(&auth.user, &state.server_id)))
}

#[cfg(test)]
mod tests {
    use crate::test_support;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::util::ServiceExt;

    #[tokio::test]
    async fn authenticate_by_name_then_me_round_trip() {
        let (state, _token, _db) = test_support::state_with_admin().await;
        let app = crate::router(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/Users/AuthenticateByName")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"Username": "admin", "Pw": "password"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["User"]["Name"], "admin");
        assert_eq!(body["User"]["HasPassword"], true);
        assert_eq!(body["User"]["Policy"]["IsAdministrator"], true);
        assert_eq!(body["ServerId"], "mariner");
        let access_token = body["AccessToken"].as_str().unwrap().to_owned();
        assert!(!access_token.is_empty());

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/Users/Me")
                    .header(
                        "authorization",
                        format!("MediaBrowser Token=\"{access_token}\", Client=\"test\""),
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["Name"], "admin");

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/Users/Me")
                    .header("authorization", "MediaBrowser Token=\"not-a-session\"")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn wrong_password_is_unauthorized() {
        let (state, _token, _db) = test_support::state_with_admin().await;
        let app = crate::router(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/Users/AuthenticateByName")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"Username": "admin", "Pw": "wrong"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        // Both "no such user" and "wrong password" are 401 — no enumeration.
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}
