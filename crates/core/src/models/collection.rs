use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// A user-owned collection (playlist) of media items.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Collection {
    pub id: i64,
    pub name: String,
    pub owner_user_id: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new collection row.
#[derive(Debug, Clone)]
pub struct NewCollection {
    pub name: String,
    pub owner_user_id: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A single membership row linking a media item to a collection.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct CollectionItem {
    pub id: i64,
    pub collection_id: i64,
    pub media_item_id: i64,
    pub position: i64,
    pub created_at: i64,
}

/// Fields needed to add an item to a collection.
#[derive(Debug, Clone)]
pub struct NewCollectionItem {
    pub collection_id: i64,
    pub media_item_id: i64,
    pub position: i64,
    pub created_at: i64,
}

// ---------------------------------------------------------------------------
// Collection repository functions
// ---------------------------------------------------------------------------

/// Insert a new collection and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewCollection) -> Result<Collection, ModelError> {
    let now = new.created_at;

    sqlx::query_as::<_, Collection>(
        "INSERT INTO collections (name, owner_user_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4) \
         RETURNING id, name, owner_user_id, created_at, updated_at",
    )
    .bind(&new.name)
    .bind(new.owner_user_id)
    .bind(now)
    .bind(now)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a collection by its id.
pub async fn find_by_id(pool: &SqlitePool, id: i64) -> Result<Collection, ModelError> {
    sqlx::query_as::<_, Collection>(
        "SELECT id, name, owner_user_id, created_at, updated_at FROM collections WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::CollectionNotFound(id.to_string()))
}

/// Find all collections owned by a given user, ordered by name.
pub async fn find_by_owner_id(
    pool: &SqlitePool,
    owner_user_id: i64,
) -> Result<Vec<Collection>, ModelError> {
    sqlx::query_as::<_, Collection>(
        "SELECT id, name, owner_user_id, created_at, updated_at \
         FROM collections WHERE owner_user_id = ?1 ORDER BY name",
    )
    .bind(owner_user_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Parameters for updating a collection's name.
#[derive(Debug, Clone)]
pub struct UpdateCollectionName {
    pub id: i64,
    pub name: String,
}

/// Update a collection's name, returning the updated row.
///
/// Returns `CollectionNotFound` if no collection with the given id exists.
pub async fn update_name(
    pool: &SqlitePool,
    params: &UpdateCollectionName,
) -> Result<Collection, ModelError> {
    let now = crate::util::now_secs()?;

    let rows = sqlx::query("UPDATE collections SET name = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(&params.name)
        .bind(now)
        .bind(params.id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?
        .rows_affected();

    if rows == 0 {
        return Err(ModelError::CollectionNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id).await
}

/// Delete a collection by its id.
///
/// Succeeds even if the collection does not exist (idempotent).
/// Collection membership rows are removed via `ON DELETE CASCADE`.
pub async fn delete(pool: &SqlitePool, id: i64) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM collections WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

/// Return the number of collections owned by a given user.
pub async fn count_by_owner_id(pool: &SqlitePool, owner_user_id: i64) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM collections WHERE owner_user_id = ?1")
        .bind(owner_user_id)
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

// ---------------------------------------------------------------------------
// CollectionItem repository functions
// ---------------------------------------------------------------------------

/// Add a media item to a collection at the given position.
///
/// Returns `DatabaseError` if the item is already in the collection
/// (UNIQUE constraint on `collection_id, media_item_id`).
pub async fn add_item(
    pool: &SqlitePool,
    new: &NewCollectionItem,
) -> Result<CollectionItem, ModelError> {
    sqlx::query_as::<_, CollectionItem>(
        "INSERT INTO collection_items (collection_id, media_item_id, position, created_at) \
         VALUES (?1, ?2, ?3, ?4) \
         RETURNING id, collection_id, media_item_id, position, created_at",
    )
    .bind(new.collection_id)
    .bind(new.media_item_id)
    .bind(new.position)
    .bind(new.created_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Parameters for removing an item from a collection.
#[derive(Debug, Clone)]
pub struct RemoveCollectionItem {
    pub collection_id: i64,
    pub media_item_id: i64,
}

/// Remove a media item from a collection by its id.
///
/// Idempotent — returns `Ok(())` even if the row does not exist.
pub async fn remove_item(
    pool: &SqlitePool,
    params: &RemoveCollectionItem,
) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM collection_items WHERE collection_id = ?1 AND media_item_id = ?2")
        .bind(params.collection_id)
        .bind(params.media_item_id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

/// Parameters for updating an item's position in a collection.
#[derive(Debug, Clone)]
pub struct UpdateItemPosition {
    pub collection_id: i64,
    pub media_item_id: i64,
    pub position: i64,
}

/// Update the position of a media item within a collection.
///
/// Returns `Ok(())` even if the row does not exist (idempotent).
pub async fn update_item_position(
    pool: &SqlitePool,
    params: &UpdateItemPosition,
) -> Result<(), ModelError> {
    sqlx::query(
        "UPDATE collection_items SET position = ?1 \
         WHERE collection_id = ?2 AND media_item_id = ?3",
    )
    .bind(params.position)
    .bind(params.collection_id)
    .bind(params.media_item_id)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

/// Find all items in a collection, ordered by position.
pub async fn find_items_by_collection_id(
    pool: &SqlitePool,
    collection_id: i64,
) -> Result<Vec<CollectionItem>, ModelError> {
    sqlx::query_as::<_, CollectionItem>(
        "SELECT id, collection_id, media_item_id, position, created_at \
         FROM collection_items WHERE collection_id = ?1 ORDER BY position",
    )
    .bind(collection_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count the number of items in a collection.
pub async fn count_items_by_collection_id(
    pool: &SqlitePool,
    collection_id: i64,
) -> Result<i64, ModelError> {
    let row: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM collection_items WHERE collection_id = ?1")
            .bind(collection_id)
            .fetch_one(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Parameters for reordering items in a collection.
#[derive(Debug, Clone)]
pub struct ReorderItems<'a> {
    pub collection_id: i64,
    pub ordering: &'a [(i64, i64)],
}

/// Reorder items in a collection by replacing the position of each item.
///
/// Takes a slice of (media_item_id, new_position) pairs. Each pair is
/// updated in a single transaction so that partial failure rolls back
/// the entire reorder.
///
/// Does **not** verify that every `media_item_id` in `ordering` actually
/// belongs to `collection_id`. An id from a different collection, or a
/// nonexistent id, silently passes through — the UPDATE matches zero rows
/// and the transaction commits successfully. This is intentional:
/// caller-level validation belongs in the HTTP layer, not the repository.
pub async fn reorder_items(pool: &SqlitePool, params: ReorderItems<'_>) -> Result<(), ModelError> {
    if params.ordering.is_empty() {
        return Ok(());
    }

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    for (media_item_id, position) in params.ordering {
        sqlx::query(
            "UPDATE collection_items SET position = ?1 \
             WHERE collection_id = ?2 AND media_item_id = ?3",
        )
        .bind(position)
        .bind(params.collection_id)
        .bind(media_item_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    }

    tx.commit()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;

    // -----------------------------------------------------------------------
    // Helper: create a test user and return the pool + user_id
    // -----------------------------------------------------------------------

    struct TestContext {
        pool: SqlitePool,
        user_id: i64,
        t: i64,
    }

    async fn setup() -> TestContext {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let user = crate::models::user::insert(
            &pool,
            &crate::models::NewUser {
                username: "testuser".to_owned(),
                password_hash: "$argon2id$v=19$m=65536,t=3,p=4$c29tZXNhbHQ$c29tZWhhc2g".to_owned(),
                display_name: None,
                is_admin: false,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert test user");

        TestContext {
            pool,
            user_id: user.id,
            t,
        }
    }

    /// Helper: insert a library and a media item, returning the media_item_id.
    async fn insert_test_media_item(pool: &SqlitePool, t: i64, suffix: &str) -> i64 {
        let lib = crate::models::library::insert(
            pool,
            &crate::models::NewLibrary {
                name: format!("TestLib_{suffix}"),
                r#type: crate::models::LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert test library");

        let item = crate::models::media_item::insert(
            pool,
            &crate::models::NewMediaItem {
                library_id: lib.id,
                path: format!("/test/movie_{suffix}.mkv"),
                size: 1_000_000_000,
                mtime: t,
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert test media item");

        item.id
    }

    // -----------------------------------------------------------------------
    // Collection tests
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn create_collection_round_trips() {
        let ctx = setup().await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Favorites".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        assert_eq!(col.name, "Favorites");
        assert_eq!(col.owner_user_id, ctx.user_id);
        assert_eq!(col.created_at, ctx.t);
        assert_eq!(col.updated_at, ctx.t);
        assert!(col.id > 0);

        // Verify find_by_id round-trips.
        let found = find_by_id(&ctx.pool, col.id).await.expect("find_by_id");
        assert_eq!(found.id, col.id);
        assert_eq!(found.name, "Favorites");
    }

    #[tokio::test]
    async fn find_collection_by_id_not_found() {
        let ctx = setup().await;

        let err = find_by_id(&ctx.pool, 9999).await.expect_err("should fail");

        assert!(
            matches!(&err, ModelError::CollectionNotFound(id) if id == "9999"),
            "expected CollectionNotFound(\"9999\"), got: {err:?}"
        );
    }

    #[tokio::test]
    async fn find_collections_by_owner_id() {
        let ctx = setup().await;

        let _a = insert(
            &ctx.pool,
            &NewCollection {
                name: "B List".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert B List");

        let _b = insert(
            &ctx.pool,
            &NewCollection {
                name: "A List".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert A List");

        let all = find_by_owner_id(&ctx.pool, ctx.user_id)
            .await
            .expect("find_by_owner_id");

        assert_eq!(all.len(), 2);
        // Ordered by name.
        assert_eq!(all[0].name, "A List");
        assert_eq!(all[1].name, "B List");
    }

    #[tokio::test]
    async fn find_collections_by_owner_id_returns_empty_when_none() {
        let ctx = setup().await;

        let all = find_by_owner_id(&ctx.pool, ctx.user_id)
            .await
            .expect("find_by_owner_id");

        assert!(all.is_empty());
    }

    #[tokio::test]
    async fn update_collection_name() {
        let ctx = setup().await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Old Name".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        tokio::time::sleep(std::time::Duration::from_secs(1)).await;

        let updated = update_name(
            &ctx.pool,
            &UpdateCollectionName {
                id: col.id,
                name: "New Name".to_owned(),
            },
        )
        .await
        .expect("update_name");

        assert_eq!(updated.id, col.id);
        assert_eq!(updated.name, "New Name");
        assert_eq!(updated.owner_user_id, ctx.user_id);
        // created_at preserved.
        assert_eq!(updated.created_at, col.created_at);
        // updated_at advanced.
        assert!(
            updated.updated_at > col.updated_at,
            "updated_at should advance"
        );
    }

    #[tokio::test]
    async fn update_nonexistent_collection_returns_not_found() {
        let ctx = setup().await;

        let err = update_name(
            &ctx.pool,
            &UpdateCollectionName {
                id: 9999,
                name: "Ghost".to_owned(),
            },
        )
        .await
        .expect_err("should fail");

        assert!(
            matches!(&err, ModelError::CollectionNotFound(id) if id == "9999"),
            "expected CollectionNotFound(\"9999\"), got: {err:?}"
        );
    }

    #[tokio::test]
    async fn delete_collection_succeeds() {
        let ctx = setup().await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "To Delete".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        delete(&ctx.pool, col.id)
            .await
            .expect("delete should succeed");

        // Verify it's gone.
        let err = find_by_id(&ctx.pool, col.id)
            .await
            .expect_err("should be gone");
        assert!(matches!(&err, ModelError::CollectionNotFound(_)));
    }

    #[tokio::test]
    async fn delete_nonexistent_collection_is_idempotent() {
        let ctx = setup().await;

        let result = delete(&ctx.pool, 9999).await;
        assert!(
            result.is_ok(),
            "deleting a non-existent collection is idempotent"
        );
    }

    #[tokio::test]
    async fn count_collections_by_owner() {
        let ctx = setup().await;

        let cnt = count_by_owner_id(&ctx.pool, ctx.user_id)
            .await
            .expect("count");
        assert_eq!(cnt, 0);

        let _col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Only One".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        let cnt = count_by_owner_id(&ctx.pool, ctx.user_id)
            .await
            .expect("count");
        assert_eq!(cnt, 1);
    }

    // -----------------------------------------------------------------------
    // CollectionItem tests
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn add_item_to_collection() {
        let ctx = setup().await;
        let media_item_id = insert_test_media_item(&ctx.pool, ctx.t, "add_test").await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Playlist".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        let item = add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id,
                position: 0,
                created_at: ctx.t,
            },
        )
        .await
        .expect("add item to collection");

        assert_eq!(item.collection_id, col.id);
        assert_eq!(item.media_item_id, media_item_id);
        assert_eq!(item.position, 0);
        assert!(item.id > 0);
    }

    #[tokio::test]
    async fn add_duplicate_item_to_collection_rejected() {
        let ctx = setup().await;
        let media_item_id = insert_test_media_item(&ctx.pool, ctx.t, "dup_test").await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Dup Test".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id,
                position: 0,
                created_at: ctx.t,
            },
        )
        .await
        .expect("first add should succeed");

        let err = add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id,
                position: 1,
                created_at: ctx.t,
            },
        )
        .await
        .expect_err("duplicate should be rejected");

        assert!(
            matches!(&err, ModelError::DatabaseError(msg) if msg.contains("UNIQUE")),
            "expected DatabaseError with UNIQUE constraint, got: {err:?}"
        );
    }

    #[tokio::test]
    async fn remove_item_from_collection() {
        let ctx = setup().await;
        let media_item_id = insert_test_media_item(&ctx.pool, ctx.t, "remove_test").await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Remove Test".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id,
                position: 0,
                created_at: ctx.t,
            },
        )
        .await
        .expect("add item");

        // Remove the item.
        remove_item(
            &ctx.pool,
            &RemoveCollectionItem {
                collection_id: col.id,
                media_item_id,
            },
        )
        .await
        .expect("remove item");

        // Verify the collection is now empty.
        let items = find_items_by_collection_id(&ctx.pool, col.id)
            .await
            .expect("find items");
        assert!(items.is_empty(), "collection should be empty after removal");
    }

    #[tokio::test]
    async fn remove_item_idempotent() {
        let ctx = setup().await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Idempotent".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        // Removing a non-existent item should not error.
        let result = remove_item(
            &ctx.pool,
            &RemoveCollectionItem {
                collection_id: col.id,
                media_item_id: 9999,
            },
        )
        .await;
        assert!(
            result.is_ok(),
            "removing a non-existent item should be idempotent"
        );
    }

    #[tokio::test]
    async fn update_item_position_idempotent_on_nonexistent_row() {
        let ctx = setup().await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Pos Idempotent".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        // Updating a position on a non-existent item should not error.
        let result = update_item_position(
            &ctx.pool,
            &UpdateItemPosition {
                collection_id: col.id,
                media_item_id: 9999,
                position: 42,
            },
        )
        .await;
        assert!(
            result.is_ok(),
            "update_item_position on a non-existent row should be idempotent"
        );
    }

    #[tokio::test]
    async fn update_item_position_works() {
        let ctx = setup().await;
        let item_a = insert_test_media_item(&ctx.pool, ctx.t, "pos_a").await;
        let item_b = insert_test_media_item(&ctx.pool, ctx.t, "pos_b").await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Reorder Test".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id: item_a,
                position: 0,
                created_at: ctx.t,
            },
        )
        .await
        .expect("add item A");

        add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id: item_b,
                position: 1,
                created_at: ctx.t,
            },
        )
        .await
        .expect("add item B");

        // Swap positions: A → 1, B → 0.
        update_item_position(
            &ctx.pool,
            &UpdateItemPosition {
                collection_id: col.id,
                media_item_id: item_a,
                position: 1,
            },
        )
        .await
        .expect("update position A");
        update_item_position(
            &ctx.pool,
            &UpdateItemPosition {
                collection_id: col.id,
                media_item_id: item_b,
                position: 0,
            },
        )
        .await
        .expect("update position B");

        let items = find_items_by_collection_id(&ctx.pool, col.id)
            .await
            .expect("find items");

        assert_eq!(items.len(), 2);
        // Now B should be first (position 0), A second (position 1).
        assert_eq!(items[0].media_item_id, item_b);
        assert_eq!(items[0].position, 0);
        assert_eq!(items[1].media_item_id, item_a);
        assert_eq!(items[1].position, 1);
    }

    #[tokio::test]
    async fn reorder_items_in_transaction() {
        let ctx = setup().await;
        let item_a = insert_test_media_item(&ctx.pool, ctx.t, "reorder_a").await;
        let item_b = insert_test_media_item(&ctx.pool, ctx.t, "reorder_b").await;
        let item_c = insert_test_media_item(&ctx.pool, ctx.t, "reorder_c").await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Transaction Reorder".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id: item_a,
                position: 0,
                created_at: ctx.t,
            },
        )
        .await
        .expect("add A");

        add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id: item_b,
                position: 1,
                created_at: ctx.t,
            },
        )
        .await
        .expect("add B");

        add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id: item_c,
                position: 2,
                created_at: ctx.t,
            },
        )
        .await
        .expect("add C");

        // Reverse order: C→0, B→1, A→2.
        reorder_items(
            &ctx.pool,
            ReorderItems {
                collection_id: col.id,
                ordering: &[(item_c, 0), (item_b, 1), (item_a, 2)],
            },
        )
        .await
        .expect("reorder items");

        let items = find_items_by_collection_id(&ctx.pool, col.id)
            .await
            .expect("find items");

        assert_eq!(items.len(), 3);
        assert_eq!(items[0].media_item_id, item_c);
        assert_eq!(items[0].position, 0);
        assert_eq!(items[1].media_item_id, item_b);
        assert_eq!(items[1].position, 1);
        assert_eq!(items[2].media_item_id, item_a);
        assert_eq!(items[2].position, 2);
    }

    #[tokio::test]
    async fn find_items_by_collection_id_returns_empty_for_empty_collection() {
        let ctx = setup().await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Empty".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        let items = find_items_by_collection_id(&ctx.pool, col.id)
            .await
            .expect("find items");
        assert!(items.is_empty());
    }

    #[tokio::test]
    async fn count_items_by_collection_id_works() {
        let ctx = setup().await;
        let item_a = insert_test_media_item(&ctx.pool, ctx.t, "count_a").await;
        let item_b = insert_test_media_item(&ctx.pool, ctx.t, "count_b").await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Count Test".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        assert_eq!(
            count_items_by_collection_id(&ctx.pool, col.id)
                .await
                .expect("count"),
            0
        );

        add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id: item_a,
                position: 0,
                created_at: ctx.t,
            },
        )
        .await
        .expect("add A");

        add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id: item_b,
                position: 1,
                created_at: ctx.t,
            },
        )
        .await
        .expect("add B");

        assert_eq!(
            count_items_by_collection_id(&ctx.pool, col.id)
                .await
                .expect("count"),
            2
        );
    }

    // -----------------------------------------------------------------------
    // CASCADE / RESTRICT behavioural tests
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn deleting_media_item_cascades_from_collection_items() {
        let ctx = setup().await;
        let media_item_id = insert_test_media_item(&ctx.pool, ctx.t, "cascade_test").await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Cascade Test".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id,
                position: 0,
                created_at: ctx.t,
            },
        )
        .await
        .expect("add item");

        // Delete the media item — the membership row should cascade.
        crate::models::media_item::delete(&ctx.pool, media_item_id)
            .await
            .expect("delete media item");

        // The collection should still exist.
        let found = find_by_id(&ctx.pool, col.id)
            .await
            .expect("collection should survive");
        assert_eq!(found.name, "Cascade Test");

        // The collection should now be empty (membership row cascaded).
        let items = find_items_by_collection_id(&ctx.pool, col.id)
            .await
            .expect("find items");
        assert!(
            items.is_empty(),
            "collection should be empty after media item deletion"
        );
    }

    #[tokio::test]
    async fn deleting_collection_cascades_its_items() {
        let ctx = setup().await;
        let media_item_id = insert_test_media_item(&ctx.pool, ctx.t, "col_cascade").await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "Will Be Deleted".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        add_item(
            &ctx.pool,
            &NewCollectionItem {
                collection_id: col.id,
                media_item_id,
                position: 0,
                created_at: ctx.t,
            },
        )
        .await
        .expect("add item");

        // Delete the collection — its items should cascade away.
        delete(&ctx.pool, col.id).await.expect("delete collection");

        // The media item should still exist (independent of the collection).
        let item = crate::models::media_item::find_by_id(&ctx.pool, media_item_id)
            .await
            .expect("media item should survive");
        assert_eq!(item.id, media_item_id);
    }

    #[tokio::test]
    async fn deleting_user_with_collections_rejected() {
        let ctx = setup().await;

        let col = insert(
            &ctx.pool,
            &NewCollection {
                name: "User Dep".to_owned(),
                owner_user_id: ctx.user_id,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert collection");

        // Attempt to delete the user — should fail with FK constraint (RESTRICT).
        let err = crate::models::user::delete(&ctx.pool, ctx.user_id)
            .await
            .expect_err("delete user should fail");

        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("foreign") || msg.contains("constraint"),
            "expected foreign key constraint error, got: {err}"
        );

        // The collection should still exist.
        let found = find_by_id(&ctx.pool, col.id)
            .await
            .expect("collection should survive");
        assert_eq!(found.name, "User Dep");
    }
}
