use crate::test_helpers::{authenticated_test_state, body_json, standard_user_state};
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
    response::Response,
};
use serde_json::{Value, json};
use tower::ServiceExt;

const START: &str = "/api/v1/auth/device/start";
const POLL: &str = "/api/v1/auth/device/poll";
const DECIDE: &str = "/api/v1/auth/device/approve";
const ME: &str = "/api/v1/auth/me";
const LOGOUT: &str = "/api/v1/auth/logout";
const DEVICES: &str = "/api/v1/me/devices";

fn app(state: crate::AppState) -> Router {
    crate::routes::auth::router()
        .merge(crate::routes::me::router())
        .merge(crate::routes::devices::router())
        .with_state(state)
}

async fn request(app: &Router, path: &str, token: &str, body: Value) -> Response {
    let method = match path {
        ME | DEVICES => "GET",
        _ => "POST",
    };
    let mut req = Request::builder().method(method).uri(path);
    if !token.is_empty() {
        req = if let Some(bearer) = token.strip_prefix("Bearer ") {
            req.header("authorization", format!("Bearer {bearer}"))
        } else {
            req.header("cookie", format!("mariner_session={token}"))
        };
    }
    let body = if body.is_null() {
        Body::empty()
    } else {
        req = req.header("content-type", "application/json");
        Body::from(body.to_string())
    };
    let response = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
    if path.starts_with("/api/v1/auth/device/") {
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert!(!response.headers().contains_key("set-cookie"));
    }
    response
}

async fn logout_everywhere(app: &Router, token: &str, expected: Option<&str>) -> StatusCode {
    let mut request = Request::delete("/api/v1/me/sessions");
    request = if token.starts_with("Bearer ") {
        request.header("authorization", token)
    } else {
        request.header("cookie", format!("mariner_session={token}"))
    };
    if let Some(id) = expected {
        request = request.header("X-Mariner-Expected-User", id);
    }
    app.clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
        .status()
}

async fn start(app: &Router) -> Value {
    let response = request(app, START, "", Value::Null).await;
    assert_eq!(response.status(), 200);
    body_json(response).await
}

fn poll(codes: &Value) -> Value {
    json!({"device_code": codes["device_code"]})
}

async fn decide(app: &Router, phone: &str, codes: &Value, approve: bool) -> StatusCode {
    let viewer = body_json(request(app, ME, phone, Value::Null).await).await;
    request(
        app,
        DECIDE,
        phone,
        json!({
            "expected_user_id": viewer["id"], "user_code": codes["user_code"], "approve": approve
        }),
    )
    .await
    .status()
}

#[tokio::test]
async fn independent_browsers_and_concurrent_tv_polls_issue_one_revocable_session() {
    let (state, admin, db) = authenticated_test_state().await;
    let (_, phone) = standard_user_state(&db, &[], Some("PG")).await;
    state
        .auth_service
        .activate_pin_override(&phone)
        .await
        .unwrap();
    let app = app(state.clone());
    let codes = start(&app).await;
    let viewer = body_json(request(&app, ME, &phone, Value::Null).await).await;
    let decision =
        json!({"expected_user_id": viewer["id"], "user_code": codes["user_code"], "approve":true});
    assert_eq!(
        request(&app, DECIDE, "", decision.clone()).await.status(),
        401
    );
    assert_eq!(
        request(&app, DECIDE, &admin, decision.clone())
            .await
            .status(),
        409
    );
    assert_eq!(request(&app, DECIDE, &phone, decision).await.status(), 204);
    assert_eq!(decide(&app, &admin, &codes, false).await, 400);
    let (first, second) = tokio::join!(
        request(&app, POLL, "", poll(&codes)),
        request(&app, POLL, "", poll(&codes))
    );
    let (success, replay) = if first.status() == 200 {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(success.status(), 200);
    assert_eq!(replay.status(), 400);
    let auth = body_json(success).await;
    assert_eq!(auth["user"], viewer);
    let token = auth["token"].as_str().unwrap();
    assert_ne!(token, phone);
    let tv = format!("Bearer {token}");
    let session = state.auth_service.validate_session(token).await.unwrap();
    assert!(!session.pin_override_active);
    assert_eq!(session.profile.max_content_rating.as_deref(), Some("PG"));
    let devices = body_json(request(&app, DEVICES, &phone, Value::Null).await).await;
    assert_eq!(devices[0]["label"], "Mariner TV");
    assert_eq!(devices[0]["active_session_count"], 1);
    let revoke = format!("{DEVICES}/{}/revoke", session.device_id.unwrap());
    assert_eq!(
        request(&app, &revoke, &admin, Value::Null).await.status(),
        404
    );
    assert_eq!(request(&app, ME, &tv, Value::Null).await.status(), 200);
    assert_eq!(
        request(&app, &revoke, &phone, Value::Null).await.status(),
        204
    );
    assert_eq!(request(&app, ME, &tv, Value::Null).await.status(), 401);
    assert_eq!(request(&app, ME, &phone, Value::Null).await.status(), 200);
}

#[tokio::test]
async fn logout_before_and_after_redemption_and_account_wide_signout() {
    let (state, phone, db) = authenticated_test_state().await;
    let (_, other) = standard_user_state(&db, &[], None).await;
    let account = state
        .auth_service
        .validate_session(&phone)
        .await
        .unwrap()
        .user
        .id;
    let laptop = state
        .auth_service
        .create_session(account.clone())
        .await
        .unwrap();
    let app = app(state.clone());
    let pending = start(&app).await;
    let issued = start(&app).await;
    for pair in [&pending, &issued] {
        assert_eq!(decide(&app, &phone, pair, true).await, 204);
    }
    let auth = body_json(request(&app, POLL, "", poll(&issued)).await).await;
    let tv = format!("Bearer {}", auth["token"].as_str().unwrap());
    assert_eq!(
        request(&app, LOGOUT, &phone, Value::Null).await.status(),
        200
    );
    assert_eq!(request(&app, POLL, "", poll(&pending)).await.status(), 400);
    assert_eq!(request(&app, ME, &tv, Value::Null).await.status(), 200);
    let remaining = start(&app).await;
    assert_eq!(decide(&app, &laptop, &remaining, true).await, 204);
    let displayed = account.to_string();
    assert_eq!(logout_everywhere(&app, &other, Some(&displayed)).await, 409);
    assert_eq!(logout_everywhere(&app, &laptop, None).await, 409);
    assert_eq!(request(&app, ME, &laptop, Value::Null).await.status(), 200);
    assert_eq!(logout_everywhere(&app, &tv, Some(&displayed)).await, 204);
    assert_eq!(
        request(&app, POLL, "", poll(&remaining)).await.status(),
        400
    );
    for gone in [&tv, &laptop] {
        assert_eq!(request(&app, ME, gone, Value::Null).await.status(), 401);
    }
    assert_eq!(request(&app, ME, &other, Value::Null).await.status(), 200);
    let devices = state.device_service.list_for_user(&account).await.unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].active_session_count, 0);
}

#[tokio::test]
async fn bearer_approval_and_tv_logout_leave_the_approver_signed_in() {
    let (state, phone, _db) = authenticated_test_state().await;
    let app = app(state);
    let codes = start(&app).await;
    assert_eq!(
        decide(&app, &format!("Bearer {phone}"), &codes, true).await,
        204
    );
    let auth = body_json(request(&app, POLL, "", poll(&codes)).await).await;
    let tv = format!("Bearer {}", auth["token"].as_str().unwrap());
    assert_eq!(request(&app, LOGOUT, &tv, Value::Null).await.status(), 200);
    assert_eq!(request(&app, ME, &tv, Value::Null).await.status(), 401);
    assert_eq!(request(&app, ME, &phone, Value::Null).await.status(), 200);
    assert_eq!(request(&app, POLL, "", poll(&codes)).await.status(), 400);
}

#[tokio::test]
async fn contract_rejection_wrong_codes_and_throttling() {
    let (state, phone, _db) = authenticated_test_state().await;
    let app = app(state);
    let codes = start(&app).await;
    assert_eq!(codes["verification_uri"], "/connect");
    assert_eq!(codes["interval"], 5);
    assert_eq!(codes["expires_in"], 300);
    let code = codes["user_code"].as_str().unwrap();
    assert_eq!(code.len(), 9);
    assert_eq!(code.as_bytes()[4], b'-');
    let wrong = request(&app, POLL, &phone, json!({"device_code": code})).await;
    assert_eq!(wrong.status(), 400);
    assert!(!body_json(wrong).await.to_string().contains(code));
    assert_eq!(request(&app, POLL, "", poll(&codes)).await.status(), 202);
    assert_eq!(request(&app, POLL, "", poll(&codes)).await.status(), 429);
    assert_eq!(decide(&app, &phone, &codes, false).await, 204);
    assert_eq!(request(&app, POLL, "", poll(&codes)).await.status(), 400);
    assert_eq!(decide(&app, &phone, &codes, true).await, 400);
    let bad = json!({"user_code":"0000-0000"});
    for _ in 0..8 {
        assert_eq!(decide(&app, &phone, &bad, true).await, 400);
    }
    assert_eq!(decide(&app, &phone, &bad, true).await, 429);
    for _ in 0..9 {
        start(&app).await;
    }
    assert_eq!(request(&app, START, "", Value::Null).await.status(), 429);
}
