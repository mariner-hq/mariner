//! Shared test helpers for API route tests.
//!
//! Two entry points:
//! - [`authenticated_test_state`] — in-memory pool, no actor. For tests of
//!   services not yet migrated to WriteActor. Switch to `test_db` on migration.
//! - [`test_support::test_db`] — file-backed pool + WriteActor on same DB.
//!   The canonical entry point for actor-backed tests.

use crate::AppState;
use mariner_core::test_support;

/// Create an `AppState` backed by an in-memory SQLite pool with migrations,
/// register the first admin account, create a session, and return both the
/// state and the session token.
///
/// ```ignore
/// let (state, token) = authenticated_test_state().await;
/// let app = my_router().with_state(state);
/// ```
///
/// When the services this test exercises are migrated to WriteActor, switch
/// to `test_support::test_db()` and pass the handle to `AppState`.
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
