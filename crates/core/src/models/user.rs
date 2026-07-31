use crate::domain::UserId;
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// An authentication-ready user model.
/// Password hashing (Argon2id, PHC format) is MAR-025 — this struct
/// stores the hash as an opaque string only.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct User {
    pub id: UserId,
    pub username: String,
    pub password_hash: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new user row.
#[derive(Debug, Clone)]
pub struct NewUser {
    pub username: String,
    pub password_hash: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Insert a new user and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewUser) -> Result<User, ModelError> {
    let is_admin_int: i64 = if new.is_admin { 1 } else { 0 };

    sqlx::query_as::<_, User>(
        "INSERT INTO users (username, password_hash, display_name, is_admin, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         RETURNING id, username, password_hash, display_name, is_admin, created_at, updated_at",
    )
    .bind(&new.username)
    .bind(&new.password_hash)
    .bind(&new.display_name)
    .bind(is_admin_int)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a user by username.
pub async fn find_by_username(pool: &SqlitePool, username: &str) -> Result<User, ModelError> {
    sqlx::query_as::<_, User>(
        "SELECT id, username, password_hash, display_name, is_admin, created_at, updated_at \
         FROM users WHERE username = ?1",
    )
    .bind(username)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::UserNotFound(username.to_owned()))
}

/// Find a user by their id.
pub async fn find_by_id(pool: &SqlitePool, id: UserId) -> Result<User, ModelError> {
    sqlx::query_as::<_, User>(
        "SELECT id, username, password_hash, display_name, is_admin, created_at, updated_at \
         FROM users WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::UserNotFound(id.to_string()))
}

/// Fields for updating an existing user.
#[derive(Debug, Clone)]
pub struct UpdateUser {
    pub id: UserId,
    pub display_name: Option<String>,
    pub is_admin: bool,
}

/// Update a user's display_name and is_admin flag by id.
/// Returns `UserNotFound` if no user with the given id exists.
pub async fn update(pool: &SqlitePool, params: &UpdateUser) -> Result<User, ModelError> {
    let is_admin_int: i64 = if params.is_admin { 1 } else { 0 };
    let now = crate::util::now_secs()?;

    let rows = sqlx::query(
        "UPDATE users SET display_name = ?1, is_admin = ?2, updated_at = ?3 WHERE id = ?4",
    )
    .bind(&params.display_name)
    .bind(is_admin_int)
    .bind(now)
    .bind(params.id)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .rows_affected();

    if rows == 0 {
        return Err(ModelError::UserNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id).await
}

/// Delete a user by id.
/// Idempotent — returns `Ok(())` even if the user does not exist.
pub async fn delete(pool: &SqlitePool, id: UserId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM users WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;

    fn phc_hash() -> String {
        // PHC-format placeholder hash — real Argon2id hashing is MAR-025.
        "$argon2id$v=19$m=65536,t=3,p=4$c29tZXNhbHQ$c29tZWhhc2g".to_owned()
    }

    #[tokio::test]
    async fn insert_user_round_trips_correctly() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let user = insert(
            &pool,
            &NewUser {
                username: "alice".to_owned(),
                password_hash: phc_hash(),
                display_name: Some("Alice Smith".to_owned()),
                is_admin: true,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert user");

        assert_eq!(user.username, "alice");
        assert_eq!(
            user.password_hash,
            phc_hash(),
            "password_hash should round-trip as opaque string"
        );
        assert_eq!(user.display_name, Some("Alice Smith".to_owned()));
        assert!(user.is_admin, "is_admin should be true");
        assert_eq!(user.created_at, t);
        assert_eq!(user.updated_at, t);

        // Verify find_by_username works.
        let found = find_by_username(&pool, "alice")
            .await
            .expect("find_by_username");
        assert_eq!(found.id, user.id);

        // Verify find_by_id works.
        let found_by_id = find_by_id(&pool, user.id).await.expect("find_by_id");
        assert_eq!(found_by_id.username, "alice");
    }

    #[tokio::test]
    async fn duplicate_username_rejected() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        // Insert the first user.
        insert(
            &pool,
            &NewUser {
                username: "bob".to_owned(),
                password_hash: phc_hash(),
                display_name: None,
                is_admin: false,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("first insert should succeed");

        // Attempt to insert a second user with the same username.
        let err = insert(
            &pool,
            &NewUser {
                username: "bob".to_owned(),
                password_hash: phc_hash(),
                display_name: None,
                is_admin: false,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect_err("duplicate username should fail");

        assert!(
            matches!(&err, ModelError::DatabaseError(msg) if msg.contains("UNIQUE")),
            "expected DatabaseError with UNIQUE constraint, got {err:?}",
        );
    }

    #[tokio::test]
    async fn find_by_username_nonexistent_returns_not_found() {
        let pool = test_support::test_pool().await;

        let err = find_by_username(&pool, "nobody")
            .await
            .expect_err("expected UserNotFound");

        assert_eq!(err, ModelError::UserNotFound("nobody".to_owned()));
    }

    #[tokio::test]
    async fn find_by_id_nonexistent_returns_not_found() {
        let pool = test_support::test_pool().await;

        let err = find_by_id(&pool, UserId(99999))
            .await
            .expect_err("expected UserNotFound");

        assert_eq!(err, ModelError::UserNotFound("99999".to_owned()));
    }

    #[tokio::test]
    async fn update_happy_path() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let user = insert(
            &pool,
            &NewUser {
                username: "carol".to_owned(),
                password_hash: phc_hash(),
                display_name: Some("Carol B".to_owned()),
                is_admin: false,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert user");

        // Wait a full second so the seconds-precision updated_at advances.
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;

        let updated = update(
            &pool,
            &UpdateUser {
                id: user.id,
                display_name: Some("Carol Davies".to_owned()),
                is_admin: true,
            },
        )
        .await
        .expect("update should succeed");

        assert_eq!(updated.id, user.id);
        assert_eq!(updated.username, "carol");
        assert_eq!(
            updated.display_name,
            Some("Carol Davies".to_owned()),
            "display_name should be updated"
        );
        assert!(updated.is_admin, "is_admin should be updated to true");
        // updated_at should advance.
        assert!(
            updated.updated_at > user.updated_at,
            "updated_at should be bumped"
        );
        // created_at should remain unchanged.
        assert_eq!(updated.created_at, user.created_at);
    }

    #[tokio::test]
    async fn update_nonexistent_returns_not_found() {
        let pool = test_support::test_pool().await;

        let err = update(
            &pool,
            &UpdateUser {
                id: UserId(99999),
                display_name: None,
                is_admin: false,
            },
        )
        .await
        .expect_err("expected UserNotFound");

        assert_eq!(err, ModelError::UserNotFound("99999".to_owned()));
    }

    #[tokio::test]
    async fn delete_happy_path() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let user = insert(
            &pool,
            &NewUser {
                username: "dave".to_owned(),
                password_hash: phc_hash(),
                display_name: None,
                is_admin: false,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert user");

        // Delete and verify it succeeds.
        delete(&pool, user.id).await.expect("delete should succeed");

        // Verify the user is gone.
        let err = find_by_id(&pool, user.id)
            .await
            .expect_err("user should not exist after delete");

        assert_eq!(err, ModelError::UserNotFound(user.id.to_string()));
    }

    #[tokio::test]
    async fn delete_nonexistent_is_idempotent() {
        let pool = test_support::test_pool().await;

        // Deleting a non-existent id should return Ok(()).
        let result = delete(&pool, UserId(99999)).await;
        assert!(
            result.is_ok(),
            "deleting a non-existent user should be idempotent"
        );
    }
}
