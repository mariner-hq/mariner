//! Shared test helpers for API route tests.
//!
//! Provides an authenticated test state so route-level tests don't have to
//! repeat the "create admin → create session" boilerplate.

use crate::AppState;
use mariner_core::test_support;
use mariner_core::write_actor::WriteActorHandle;

/// Create a WriteActorHandle for tests — connected to the same temp DB as the pool.
pub async fn test_actor_handle() -> (WriteActorHandle, tempfile::TempDir) {
    test_support::test_write_actor().await
}

/// Shortcut: create a pool, actor handle, and temp dir for tests.
pub async fn test_pool_and_actor() -> (sqlx::SqlitePool, WriteActorHandle, tempfile::TempDir) {
    test_support::test_pool_with_actor().await
}

/// Create an `AppState` backed by an in-memory SQLite pool with migrations,
/// register the first admin account, create a session, and return both the
/// state and the session token. Use the token in a cookie header for
/// authenticated requests:
///
/// ```ignore
/// let (state, token) = authenticated_test_state().await;
/// let app = my_router().with_state(state);
/// let res = app.oneshot(
///     Request::builder()
///         .header("cookie", format!("mariner_session={token}"))
///         ...
/// ).await.unwrap();
/// ```
pub async fn authenticated_test_state() -> (AppState, String) {
    let pool = test_support::test_pool().await;
    let state = AppState::new(pool, None);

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

    (state, token)
}
