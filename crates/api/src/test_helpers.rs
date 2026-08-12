//! Shared test helpers for API route tests.
//!
//! Two entry points:
//! - [`authenticated_test_state`] — file-backed pool + WriteActor on same DB.
//!   The canonical entry point for actor-backed tests. Injects handles into
//!   all services that need them.
//! - [`test_support::test_db`] — file-backed pool + WriteActor on same DB.
//!   Direct access when you need `TestDb` directly.

use crate::AppState;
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
    let state = AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);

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
