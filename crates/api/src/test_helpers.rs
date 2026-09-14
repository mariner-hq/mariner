//! Shared test helpers for API route tests.
//!
//! Two entry points:
//! - [`authenticated_test_state`] — file-backed pool + WriteActor on same DB.
//!   The canonical entry point for actor-backed tests. Injects handles into
//!   all services that need them.
//! - [`test_support::test_db`] — file-backed pool + WriteActor on same DB.
//!   Direct access when you need `TestDb` directly.

use crate::AppState;
use http_body_util::BodyExt;
use mariner_core::domain::LibraryId;
use mariner_core::test_support;
use mariner_core::test_support::TestDb;

/// Create an `AppState` backed by a file-backed SQLite pool with a spawned
/// WriteActor, inject handles into all migrated services, register the first
/// admin account, create a session, and return the state, token, and TestDb
/// (to keep the temp database alive).
///
/// ```ignore
/// let (state, token, _db) = authenticated_test_state().await;
/// let app = my_router().with_state(state);
/// ```
pub async fn authenticated_test_state() -> (AppState, String, TestDb) {
    let db = test_support::test_db().await;
    let state = AppState::new(db.pool.clone(), None)
        .with_write_actor_all(&db.handle)
        .with_markers(mariner_core::services::MarkerService::new(
            db.pool.clone(),
            db.handle.clone(),
        ));

    let user = state
        .user_service
        .register_first_admin("admin", "password", None)
        .await
        .expect("register admin for test");
    let token = state
        .auth_service
        .create_session(user.id)
        .await
        .expect("create session for test");

    (state, token, db)
}

/// Register a standard (non-admin) account on an existing test DB, granted
/// exactly `granted` libraries and optionally capped at `max_content_rating`,
/// and return its session token.
///
/// The grants path counterpart of [`authenticated_test_state`] — standard users
/// see only granted libraries (MAR-033), so tests that assert scoping seed
/// their libraries first and then call this. The caller keeps `db` alive.
pub async fn standard_user_state(
    db: &TestDb,
    granted: &[LibraryId],
    max_content_rating: Option<&str>,
) -> (AppState, String) {
    let state = AppState::new(db.pool.clone(), None)
        .with_write_actor_all(&db.handle)
        .with_markers(mariner_core::services::MarkerService::new(
            db.pool.clone(),
            db.handle.clone(),
        ));

    let user = state
        .user_service
        .create_user("viewer", "password", None, false)
        .await
        .expect("create standard user");
    if let Some(rating) = max_content_rating {
        state
            .user_service
            .update_user(user.id.clone(), None, false, Some(rating), None)
            .await
            .expect("set content rating");
    }
    for library_id in granted {
        state
            .user_service
            .grant_library(user.id.clone(), library_id.clone())
            .await
            .expect("grant library");
    }
    let token = state
        .auth_service
        .create_session(user.id)
        .await
        .expect("create session");

    (state, token)
}

/// Collect a response body and parse it as JSON. Shared by route test modules.
pub async fn body_json(response: axum::response::Response) -> serde_json::Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}
