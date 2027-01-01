use super::*;
use crate::test_support;
use mariner_types::providers::{ProviderMediaType, ProviderSeason};
use sqlx::sqlite::SqliteConnectOptions;

#[tokio::test]
async fn actor_single_command_succeeds() {
    let (mut actor, handle) = new_test_actor().await;
    tokio::spawn(async move { actor.run().await });

    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    let (tx, rx) = oneshot::channel();
    handle
        .send_low(WriteCommand::ClearMissingBatch {
            item_ids: Vec::new(),
            reply: tx,
        })
        .await
        .unwrap();

    let result = rx.await.unwrap();
    assert!(result.is_ok());
}

#[tokio::test]
async fn actor_batch_drains_both_channels() {
    let (mut actor, handle) = new_test_actor().await;
    tokio::spawn(async move { actor.run().await });

    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    let (tx1, rx1) = oneshot::channel();
    let (tx2, rx2) = oneshot::channel();

    handle
        .send_low(WriteCommand::ClearMissingBatch {
            item_ids: Vec::new(),
            reply: tx1,
        })
        .await
        .unwrap();
    handle
        .send_high(WriteCommand::ClearMissingBatch {
            item_ids: Vec::new(),
            reply: tx2,
        })
        .await
        .unwrap();

    assert!(rx1.await.unwrap().is_ok());
    assert!(rx2.await.unwrap().is_ok());
}

#[tokio::test]
async fn actor_connection_must_enforce_foreign_keys() {
    let mut disabled = SqliteConnectOptions::new()
        .filename(":memory:")
        .create_if_missing(true)
        .pragma("foreign_keys", "OFF")
        .connect()
        .await
        .expect("open connection with FKs disabled");
    let err = assert_foreign_keys(&mut disabled)
        .await
        .expect_err("writer assertion must reject disabled FKs");
    assert!(matches!(err, WriteError::ForeignKeysDisabled));

    let mut enabled = SqliteConnectOptions::new()
        .filename(":memory:")
        .create_if_missing(true)
        .pragma("foreign_keys", "ON")
        .connect()
        .await
        .expect("open connection with FKs enabled");
    assert_foreign_keys(&mut enabled)
        .await
        .expect("enabled connection passes");
}

#[tokio::test]
async fn actor_handle_drop_does_not_panic() {
    let (_actor, handle) = new_test_actor().await;

    let (tx, _rx) = oneshot::channel();
    handle
        .send_low(WriteCommand::ClearMissingBatch {
            item_ids: Vec::new(),
            reply: tx,
        })
        .await
        .unwrap();
    // The actor isn't spawned, so this only proves construction and send don't
    // panic.
}

/// A failure in one command must not affect unrelated commands in the batch.
#[tokio::test]
async fn batch_savepoint_isolates_failures() {
    let (mut actor, handle) = new_test_actor().await;

    // Both sent before spawn so they land in the same batch.
    let (tx1, rx1) = oneshot::channel();
    handle
        .send_low(WriteCommand::GenericInsert {
            table: TableName::MediaItems,
            columns: vec![
                "id",
                "library_id",
                "path",
                "size",
                "mtime",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text("valid-row"),
                SqlValue::text("lib-1"),
                SqlValue::text("/tmp/valid.mkv"),
                SqlValue::integer(100),
                SqlValue::integer(1000),
                SqlValue::integer(1),
                SqlValue::integer(1),
            ],
            reply: tx1,
        })
        .await
        .unwrap();

    let (tx2, rx2) = oneshot::channel();
    handle
        .send_low(WriteCommand::GenericInsert {
            table: TableName::MediaItems,
            columns: vec![
                "id",
                "library_id",
                "path",
                "size",
                "mtime",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text("valid-row"),
                SqlValue::text("lib-1"),
                SqlValue::text("/tmp/dupe.mkv"),
                SqlValue::integer(200),
                SqlValue::integer(2000),
                SqlValue::integer(2),
                SqlValue::integer(2),
            ],
            reply: tx2,
        })
        .await
        .unwrap();

    tokio::spawn(async move { actor.run().await });

    let r1 = rx1.await.unwrap();
    let r2 = rx2.await.unwrap();

    assert!(r1.is_ok(), "first (valid) insert must succeed");
    assert!(r2.is_err(), "second (duplicate) insert must fail");

    assert!(
        format!("{r2:?}").contains("UNIQUE"),
        "error should mention UNIQUE constraint, got: {r2:?}"
    );
}

/// A profile failure must undo the account insert, pinning the "no account
/// without a profile" invariant against a refactor that splits the INSERTs.
#[tokio::test]
async fn create_user_with_profile_is_atomic() {
    let db = test_support::test_db().await;
    let existing = test_support::seed_user(&db.handle, "existing", false).await;
    let existing_profile = crate::models::profile::find_by_user_id(&db.pool, existing.id.clone())
        .await
        .expect("seeded account has a profile");

    let now = test_support::now_secs();
    let (tx, rx) = oneshot::channel();
    db.handle
        .send_high(WriteCommand::CreateUserWithProfile {
            first_only: false,
            user: NewUser {
                username: "ghost".to_owned(),
                password_hash: "hash".to_owned(),
                display_name: Some("Ghost".to_owned()),
                is_admin: false,
                created_at: now,
                updated_at: now,
            },
            // Reusing the existing profile id makes the profile INSERT fail after
            // the account INSERT has already run.
            profile: NewProfile {
                user_id: crate::UserId::new(),
                display_name: "Ghost".to_owned(),
                kind: mariner_types::ProfileKind::Standard,
                avatar_key: None,
                theme_id: None,
                max_content_rating: None,
                created_at: now,
                updated_at: now,
            },
            profile_id: existing_profile.id.clone(),
            reply: tx,
        })
        .await
        .expect("actor running");

    let result = rx.await.expect("reply");
    assert!(
        result.is_err(),
        "conflicting profile id must fail the command"
    );

    let accounts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = 'ghost'")
        .fetch_one(&db.pool)
        .await
        .expect("count accounts");
    assert_eq!(
        accounts, 0,
        "the account insert must roll back with the failed profile insert"
    );
}

/// Both commands insert the same id, so whichever runs first wins and the
/// second hits UNIQUE — high-prio must therefore be first in the batch.
#[tokio::test]
async fn priority_ordering_high_executes_before_low() {
    let (mut actor, handle) = new_test_actor().await;

    // Low is sent first, so a correct outcome proves drain order, not send order.
    let (tx_low, rx_low) = oneshot::channel();
    handle
        .send_low(WriteCommand::GenericInsert {
            table: TableName::MediaItems,
            columns: vec![
                "id",
                "library_id",
                "path",
                "size",
                "mtime",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text("order-test"),
                SqlValue::text("lib-1"),
                SqlValue::text("/tmp/low.mkv"),
                SqlValue::integer(100),
                SqlValue::integer(1000),
                SqlValue::integer(1),
                SqlValue::integer(1),
            ],
            reply: tx_low,
        })
        .await
        .unwrap();

    // Same id: drain pulls high_prio first, so high-prio is earlier in the batch.
    let (tx_high, rx_high) = oneshot::channel();
    handle
        .send_high(WriteCommand::GenericInsert {
            table: TableName::MediaItems,
            columns: vec![
                "id",
                "library_id",
                "path",
                "size",
                "mtime",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text("order-test"),
                SqlValue::text("lib-1"),
                SqlValue::text("/tmp/high.mkv"),
                SqlValue::integer(200),
                SqlValue::integer(2000),
                SqlValue::integer(2),
                SqlValue::integer(2),
            ],
            reply: tx_high,
        })
        .await
        .unwrap();

    tokio::spawn(async move { actor.run().await });

    let r_high = rx_high.await.unwrap();
    let r_low = rx_low.await.unwrap();

    assert!(
        r_high.is_ok(),
        "high-prio (first in batch) must succeed, got: {r_high:?}"
    );
    assert!(
        r_low.is_err(),
        "low-prio (second in batch) must hit UNIQUE conflict, got: {r_low:?}"
    );
}

/// A panicking handler must not kill the actor; later batches still process.
#[tokio::test]
async fn actor_panic_recovery_continues_processing() {
    let (mut actor, handle) = new_test_actor().await;
    tokio::spawn(async move { actor.run().await });
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    let (tx_panic, rx_panic) = oneshot::channel();
    handle
        .send_low(WriteCommand::TestPanic { reply: tx_panic })
        .await
        .unwrap();

    let r = rx_panic.await.unwrap();
    assert!(
        matches!(r, Err(WriteError::ActorPanicked)),
        "panic must yield ActorPanicked, got: {r:?}"
    );

    let (tx_ok, rx_ok) = oneshot::channel();
    handle
        .send_low(WriteCommand::ClearMissingBatch {
            item_ids: Vec::new(),
            reply: tx_ok,
        })
        .await
        .unwrap();

    let r2 = rx_ok.await.unwrap();
    assert!(r2.is_ok(), "actor must still process commands after panic");
}

/// A panicking command must not affect its siblings: cmd1's work commits and
/// cmd2's caller gets ActorPanicked.
#[tokio::test]
async fn panic_isolation_in_batch_does_not_affect_sibling_commands() {
    let (mut actor, handle) = new_test_actor().await;

    // Queue both commands before spawning → same batch.
    let (tx_ok, rx_ok) = oneshot::channel();
    handle
        .send_low(WriteCommand::GenericInsert {
            table: TableName::MediaItems,
            columns: vec![
                "id",
                "library_id",
                "path",
                "size",
                "mtime",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text("panic-isolation-ok"),
                SqlValue::text("lib-1"),
                SqlValue::text("/tmp/ok.mkv"),
                SqlValue::integer(100),
                SqlValue::integer(1000),
                SqlValue::integer(1),
                SqlValue::integer(1),
            ],
            reply: tx_ok,
        })
        .await
        .unwrap();

    let (tx_panic, rx_panic) = oneshot::channel();
    handle
        .send_low(WriteCommand::TestPanic { reply: tx_panic })
        .await
        .unwrap();

    tokio::spawn(async move { actor.run().await });

    let r_ok = rx_ok.await.unwrap();
    let r_panic = rx_panic.await.unwrap();

    assert!(
        r_ok.is_ok(),
        "cmd1 (valid insert) must succeed despite sibling panic, got: {r_ok:?}"
    );
    assert!(
        matches!(r_panic, Err(WriteError::ActorPanicked)),
        "cmd2 (TestPanic) must yield ActorPanicked, got: {r_panic:?}"
    );
}

#[tokio::test]
async fn generic_insert_writes_correct_row() {
    let (mut actor, handle) = new_test_actor().await;
    tokio::spawn(async move { actor.run().await });
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    let item_id = ItemId::new();
    let lib_id = LibraryId::new();

    let (tx, rx) = oneshot::channel();
    handle
        .send_low(WriteCommand::GenericInsert {
            table: TableName::MediaItems,
            columns: vec![
                "id",
                "library_id",
                "path",
                "size",
                "mtime",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(item_id.to_string()),
                SqlValue::text(lib_id.to_string()),
                SqlValue::text("/tmp/movie.mkv"),
                SqlValue::integer(1024),
                SqlValue::integer(9999),
                SqlValue::integer(1),
                SqlValue::integer(1),
            ],
            reply: tx,
        })
        .await
        .unwrap();

    let result = rx.await.unwrap();
    assert!(result.is_ok(), "GenericInsert should succeed");
    assert_eq!(result.unwrap(), 1, "should affect 1 row");
}

#[tokio::test]
async fn generic_delete_removes_row() {
    let (mut actor, handle) = new_test_actor().await;

    // Insert directly on the connection so the row exists outside any batch.
    let item_id = "del-test";
    let lib_id = "lib-del";
    sqlx::query(
        "INSERT INTO media_items (id, library_id, path, size, mtime, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(item_id)
    .bind(lib_id)
    .bind("/tmp/del.mkv")
    .bind(100i64)
    .bind(1000i64)
    .bind(1i64)
    .bind(1i64)
    .execute(&mut actor.conn)
    .await
    .expect("insert row for delete test");

    tokio::spawn(async move { actor.run().await });
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    let (tx, rx) = oneshot::channel();
    handle
        .send_low(WriteCommand::GenericDelete {
            table: TableName::MediaItems,
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(item_id)],
            reply: tx,
        })
        .await
        .unwrap();

    let result = rx.await.unwrap();
    assert!(result.is_ok(), "GenericDelete should succeed");
    assert_eq!(result.unwrap(), 1, "should delete 1 row");
}

/// Two providers spelling the same genre differently ("Science Fiction" vs
/// "Science-Fiction") reconcile to one row, so later id-first lookups chain.
#[tokio::test]
async fn write_genres_dedups_cross_provider_spellings() {
    let (mut actor, _handle) = new_test_actor().await;

    let item_id = ItemId::new();
    sqlx::query(
        "INSERT INTO media_items (id, library_id, path, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
    )
    .bind(item_id.as_str())
    .bind("lib-tv")
    .bind("/tv/show/s01e01.mkv")
    .bind(1i64)
    .bind(1i64)
    .execute(&mut actor.conn)
    .await
    .expect("insert media item for genre test");

    let genre = |name: &str, provider_id: &str| {
        vec![ProviderGenre {
            provider_id: Some(provider_id.to_owned()),
            name: name.to_owned(),
            remote_ids: vec![],
            canonical_key: None,
        }]
    };

    actor
        .write_genres(item_id.clone(), "tmdb", &genre("Science Fiction", "878"))
        .await
        .expect("write tmdb genres");
    actor
        .write_genres(item_id.clone(), "tvdb", &genre("Science-Fiction", "120"))
        .await
        .expect("write tvdb genres");

    let count: i64 = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM genres")
        .fetch_one(&mut actor.conn)
        .await
        .expect("count genres");
    assert_eq!(count, 1, "cross-provider spellings must dedup to one row");

    let name: String = sqlx::query_scalar::<_, String>("SELECT name FROM genres LIMIT 1")
        .fetch_one(&mut actor.conn)
        .await
        .expect("genre name");
    assert_eq!(name, "Science Fiction", "first-seen display name wins");

    let keys: i64 = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM provider_ids \
             WHERE entity_type = 'genre' AND entity_id = (SELECT id FROM genres LIMIT 1)",
    )
    .fetch_one(&mut actor.conn)
    .await
    .expect("count provider ids");
    assert_eq!(keys, 2, "both provider ids recorded on the single row");
}

/// Order and enrichment language do not create duplicate genre rows: TMDb's
/// localized Arabic names resolve by its language-independent genre ids, TVDb
/// resolves by canonical name, and both land on the same canonical row.
#[tokio::test]
async fn write_genres_mixed_provider_language_order_yields_one_canonical_row() {
    let (mut actor, _handle) = new_test_actor().await;

    let first_item = ItemId::new();
    let second_item = ItemId::new();
    for item in [&first_item, &second_item] {
        sqlx::query(
            "INSERT INTO media_items (id, library_id, path, created_at, updated_at) \
             VALUES (?1, 'lib-tv', '/tv/show/order.mkv', 1, 1)",
        )
        .bind(item.to_string())
        .execute(&mut actor.conn)
        .await
        .expect("insert media item for genre order test");
    }

    let tmdb = vec![
        ProviderGenre {
            provider_id: Some("28".to_owned()),
            name: "حركة".to_owned(),
            remote_ids: vec![],
            canonical_key: Some("action".to_owned()),
        },
        ProviderGenre {
            provider_id: Some("53".to_owned()),
            name: "إثارة".to_owned(),
            remote_ids: vec![],
            canonical_key: Some("thriller".to_owned()),
        },
    ];
    let tvdb = vec![
        ProviderGenre {
            provider_id: Some("19".to_owned()),
            name: "Action".to_owned(),
            remote_ids: vec![],
            canonical_key: None,
        },
        ProviderGenre {
            provider_id: Some("20".to_owned()),
            name: "Thriller".to_owned(),
            remote_ids: vec![],
            canonical_key: None,
        },
    ];

    // Arabic TMDb first, then English TVDb — and the reverse on the second item.
    actor
        .write_genres(first_item.clone(), "tmdb", &tmdb)
        .await
        .expect("write tmdb genres first");
    actor
        .write_genres(first_item.clone(), "tvdb", &tvdb)
        .await
        .expect("write tvdb genres second");
    actor
        .write_genres(second_item.clone(), "tvdb", &tvdb)
        .await
        .expect("write tvdb genres first");
    actor
        .write_genres(second_item.clone(), "tmdb", &tmdb)
        .await
        .expect("write tmdb genres second");

    let rows: Vec<(String, String)> = sqlx::query_as("SELECT key, name FROM genres ORDER BY key")
        .fetch_all(&mut actor.conn)
        .await
        .expect("read genres");
    assert_eq!(
        rows,
        vec![
            ("action".to_owned(), "Action".to_owned()),
            ("thriller".to_owned(), "Thriller".to_owned()),
        ],
        "one canonical row per concept across providers and languages"
    );

    let action_tags: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM media_item_genres mig JOIN genres g ON g.id = mig.genre_id \
         WHERE g.key = 'action'",
    )
    .fetch_one(&mut actor.conn)
    .await
    .expect("count action tags");
    assert_eq!(action_tags, 2, "both items share the canonical Action row");

    let bindings: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM provider_ids WHERE entity_type = 'genre'")
            .fetch_one(&mut actor.conn)
            .await
            .expect("count provider bindings");
    assert_eq!(
        bindings, 4,
        "each provider flavour bound to its canonical row"
    );
}

/// A persisted provider-id binding wins over a changed provider label, so an
/// open-tail genre keeps one canonical row across renames/languages.
#[tokio::test]
async fn write_genres_reuses_provider_binding_when_label_changes() {
    let (mut actor, _handle) = new_test_actor().await;

    let item_id = ItemId::new();
    sqlx::query(
        "INSERT INTO media_items (id, library_id, path, created_at, updated_at) \
         VALUES (?1, 'lib-tv', '/tv/show/rename.mkv', 1, 1)",
    )
    .bind(item_id.to_string())
    .execute(&mut actor.conn)
    .await
    .expect("insert media item for genre binding test");

    let first = vec![ProviderGenre {
        provider_id: Some("mb-genre-777".to_owned()),
        name: "Neo-Noir".to_owned(),
        remote_ids: vec![],
        canonical_key: None,
    }];
    let renamed = vec![ProviderGenre {
        provider_id: Some("mb-genre-777".to_owned()),
        name: "Neo Noir Cinema".to_owned(),
        remote_ids: vec![],
        canonical_key: None,
    }];

    actor
        .write_genres(item_id.clone(), "musicbrainz", &first)
        .await
        .expect("first enrichment");
    actor
        .write_genres(item_id.clone(), "musicbrainz", &renamed)
        .await
        .expect("renamed enrichment");

    let rows: Vec<(String, String)> = sqlx::query_as("SELECT id, name FROM genres ORDER BY key")
        .fetch_all(&mut actor.conn)
        .await
        .expect("read genres");
    assert_eq!(rows.len(), 1, "one provider id keeps one genre row");
    assert_eq!(rows[0].1, "Neo-Noir", "first-seen label is retained");

    let bindings: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM provider_ids WHERE entity_type = 'genre'")
            .fetch_one(&mut actor.conn)
            .await
            .expect("count provider bindings");
    assert_eq!(bindings, 1, "binding stays on the reused row");
}

async fn new_test_actor() -> (WriteActor, WriteActorHandle) {
    let conn = crate::db::sqlite_memory_options()
        .connect()
        .await
        .expect("in-memory actor connection");

    let (mut actor, handle) = {
        let (high_tx, high_rx) = mpsc::channel(super::HIGH_PRIORITY_CAPACITY);
        let (low_tx, low_rx) = mpsc::channel(super::LOW_PRIORITY_CAPACITY);

        let shutdown = tokio_util::sync::CancellationToken::new();
        let health = WriteHealth::initial();
        let h = WriteActorHandle {
            matches: Default::default(),
            high_prio: high_tx,
            low_prio: low_tx,
            shutdown: shutdown.clone(),
            health: health.clone(),
        };

        let a = WriteActor {
            high_prio: high_rx,
            low_prio: low_rx,
            shutdown,
            health,
            command_timeout: super::DEFAULT_COMMAND_TIMEOUT,
            conn,
            pending_low: None,
        };

        (a, h)
    };

    // Minimal schema for tests.
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS media_items (
                id TEXT PRIMARY KEY,
                library_id TEXT NOT NULL,
                path TEXT NOT NULL,
                size INTEGER,
                mtime INTEGER,
                missing INTEGER DEFAULT 0,
                file_size INTEGER,
                file_mtime INTEGER,
                missing_since INTEGER,
                season_id TEXT,
                episode_number INTEGER,
                album_id TEXT,
                track_number INTEGER,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            )",
    )
    .execute(&mut actor.conn)
    .await
    .expect("create media_items table");

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS test_counter (
                id TEXT PRIMARY KEY,
                value INTEGER NOT NULL
            )",
    )
    .execute(&mut actor.conn)
    .await
    .expect("create test_counter table");

    // Mirrors the real migrations; the UNIQUE triplet drives the ON CONFLICT
    // upsert in insert_entity_provider_ids.
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS genres (
                id TEXT PRIMARY KEY,
                key TEXT NOT NULL UNIQUE,
                name TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            )",
    )
    .execute(&mut actor.conn)
    .await
    .expect("create genres table");
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS media_item_genres (
                id TEXT PRIMARY KEY,
                media_item_id TEXT NOT NULL,
                genre_id TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                UNIQUE(media_item_id, genre_id)
            )",
    )
    .execute(&mut actor.conn)
    .await
    .expect("create media_item_genres table");
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS provider_ids (
                id TEXT PRIMARY KEY,
                entity_type TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                provider TEXT NOT NULL,
                provider_key TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                UNIQUE(entity_type, provider, provider_key)
            )",
    )
    .execute(&mut actor.conn)
    .await
    .expect("create provider_ids table");
    // Mirrors the real migrations: `people` plus its headshot cache rows.
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS people (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                provider_id TEXT,
                headshot_url TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            )",
    )
    .execute(&mut actor.conn)
    .await
    .expect("create people table");
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS people_images (
                id TEXT PRIMARY KEY,
                person_id TEXT NOT NULL REFERENCES people(id) ON DELETE RESTRICT,
                kind TEXT NOT NULL,
                provider TEXT NOT NULL,
                url TEXT NOT NULL,
                width INTEGER,
                height INTEGER,
                language TEXT,
                score REAL,
                sort INTEGER,
                content_type TEXT,
                cached_at INTEGER,
                cached_size INTEGER,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                UNIQUE(person_id, kind, url)
            )",
    )
    .execute(&mut actor.conn)
    .await
    .expect("create people_images table");

    (actor, handle)
}

#[tokio::test]
async fn shutdown_stops_the_actor_and_rejects_new_sends() {
    let (actor, handle) = new_test_actor().await;
    let health = handle.health();
    let task = actor.spawn();
    handle.shutdown();
    tokio::time::timeout(std::time::Duration::from_secs(2), task)
        .await
        .expect("actor exits after shutdown")
        .expect("actor task joins");
    assert!(!health.is_healthy(), "stopped actor must report unhealthy");

    let (tx, _rx) = oneshot::channel();
    let result = handle
        .send_high(WriteCommand::TestPanic { reply: tx })
        .await;
    assert!(
        matches!(result, Err(WriteError::NotRunning)),
        "a stopped actor must reject new writes: {result:?}"
    );
}

#[tokio::test]
async fn slow_command_times_out_and_stops_the_actor() {
    let (mut actor, handle) = new_test_actor().await;
    actor.command_timeout = std::time::Duration::from_millis(25);
    let health = handle.health();
    let task = actor.spawn();

    let (tx, rx) = oneshot::channel();
    handle
        .send_high(WriteCommand::TestSlow {
            duration_ms: 500,
            reply: tx,
        })
        .await
        .expect("send slow command");

    let result = tokio::time::timeout(std::time::Duration::from_secs(1), rx)
        .await
        .expect("reply must be bounded by command timeout")
        .expect("reply channel open");
    assert!(
        matches!(result, Err(WriteError::TimedOut)),
        "slow command must yield TimedOut, got {result:?}"
    );
    tokio::time::timeout(std::time::Duration::from_secs(1), task)
        .await
        .expect("actor must stop after timeout")
        .expect("actor task must not panic");
    assert!(
        !health.is_healthy(),
        "timed-out actor must report unhealthy"
    );
}

#[tokio::test]
async fn high_priority_batch_does_not_wait_for_queued_low_batch() {
    let (actor, handle) = new_test_actor().await;

    // Queue low first and high second before starting the actor: both are
    // pending when the first batch is chosen. The high reply must not wait for
    // the slow low command to finish.
    let (slow_tx, slow_rx) = oneshot::channel();
    handle
        .send_low(WriteCommand::TestSlow {
            duration_ms: 250,
            reply: slow_tx,
        })
        .await
        .expect("send slow low command");
    let (high_tx, high_rx) = oneshot::channel();
    handle
        .send_high(WriteCommand::ClearMissingBatch {
            item_ids: Vec::new(),
            reply: high_tx,
        })
        .await
        .expect("send high command");

    let task = actor.spawn();
    let high = tokio::time::timeout(std::time::Duration::from_millis(150), high_rx)
        .await
        .expect("high-priority reply must not wait for the low batch")
        .expect("high reply channel open");
    assert!(high.is_ok(), "high command failed: {high:?}");

    let slow = tokio::time::timeout(std::time::Duration::from_secs(2), slow_rx)
        .await
        .expect("slow low command completes")
        .expect("slow reply channel open");
    assert!(slow.is_ok(), "slow low command failed: {slow:?}");

    handle.shutdown();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(1), task).await;
}

#[test]
fn show_enrichment_commands_are_exclusive_background() {
    let metadata = Arc::new(ProviderMetadata::default());
    let (start_tx, _start_rx) = oneshot::channel();
    let start = WriteCommand::EnrichShowStart {
        show_id: ShowId::new(),
        metadata: Arc::clone(&metadata),
        refresh: false,
        reply: start_tx,
    };
    assert!(start.is_exclusive_background());
    let (episodes_tx, _episodes_rx) = oneshot::channel();
    let episodes = WriteCommand::EnrichShowEpisodes {
        checked: None,
        show_id: ShowId::new(),
        library_id: LibraryId::new(),
        metadata: Arc::clone(&metadata),
        episodes: Vec::new(),
        refresh: false,
        reply: episodes_tx,
    };
    assert!(episodes.is_exclusive_background());
    let (finish_tx, _finish_rx) = oneshot::channel();
    let finish = WriteCommand::EnrichShowFinish {
        show_id: ShowId::new(),
        library_id: LibraryId::new(),
        metadata,
        reply: finish_tx,
    };
    assert!(finish.is_exclusive_background());
}

#[tokio::test]
async fn exclusive_background_command_is_held_for_its_own_batch() {
    let (mut actor, handle) = new_test_actor().await;
    let (tx1, _rx1) = oneshot::channel();
    handle
        .send_low(WriteCommand::ClearMissingBatch {
            item_ids: Vec::new(),
            reply: tx1,
        })
        .await
        .expect("send ordinary low command");
    let (tx2, _rx2) = oneshot::channel();
    handle
        .send_low(WriteCommand::EnrichShowEpisodes {
            checked: None,
            show_id: ShowId::new(),
            library_id: LibraryId::new(),
            metadata: Arc::new(ProviderMetadata::default()),
            episodes: Vec::new(),
            refresh: false,
            reply: tx2,
        })
        .await
        .expect("send exclusive low command");
    let (tx3, _rx3) = oneshot::channel();
    handle
        .send_low(WriteCommand::ClearMissingBatch {
            item_ids: Vec::new(),
            reply: tx3,
        })
        .await
        .expect("send trailing low command");

    let mut batch = Vec::new();
    actor.drain_low_batch(&mut batch);
    assert_eq!(
        batch.len(),
        1,
        "low batch must stop before an exclusive background command"
    );
    assert!(
        matches!(
            actor.pending_low,
            Some(WriteCommand::EnrichShowEpisodes { .. })
        ),
        "exclusive command must be deferred to its own batch"
    );
}

#[tokio::test]
async fn high_priority_runs_between_exclusive_background_commands() {
    let (actor, handle) = new_test_actor().await;
    let task = actor.spawn();

    let (first_started_tx, mut first_started_rx) = tokio::sync::mpsc::unbounded_channel();
    let (first_tx, first_rx) = oneshot::channel();
    handle
        .send_low(WriteCommand::TestSlowExclusive {
            duration_ms: 20,
            started: Some(first_started_tx),
            reply: first_tx,
        })
        .await
        .expect("send first exclusive command");
    first_started_rx
        .recv()
        .await
        .expect("first command started");

    // Queue two more exclusive background commands while the first is running.
    let (second_started_tx, mut second_started_rx) = tokio::sync::mpsc::unbounded_channel();
    let (second_tx, second_rx) = oneshot::channel();
    handle
        .send_low(WriteCommand::TestSlowExclusive {
            duration_ms: 180,
            started: Some(second_started_tx),
            reply: second_tx,
        })
        .await
        .expect("send second exclusive command");
    let (third_tx, third_rx) = oneshot::channel();
    handle
        .send_low(WriteCommand::TestSlowExclusive {
            duration_ms: 400,
            started: None,
            reply: third_tx,
        })
        .await
        .expect("send third exclusive command");

    second_started_rx
        .recv()
        .await
        .expect("second command started");
    let (high_tx, high_rx) = oneshot::channel();
    handle
        .send_high(WriteCommand::ClearMissingBatch {
            item_ids: Vec::new(),
            reply: high_tx,
        })
        .await
        .expect("send high command");

    let high = tokio::time::timeout(std::time::Duration::from_millis(320), high_rx)
        .await
        .expect("high-priority command must run between exclusive chunks")
        .expect("high reply channel open");
    assert!(high.is_ok(), "high command failed: {high:?}");

    for (label, rx) in [
        ("first", first_rx),
        ("second", second_rx),
        ("third", third_rx),
    ] {
        let result = tokio::time::timeout(std::time::Duration::from_secs(2), rx)
            .await
            .unwrap_or_else(|_| panic!("{label} exclusive command completes"))
            .expect("exclusive reply channel open");
        assert!(result.is_ok(), "{label} command failed: {result:?}");
    }

    handle.shutdown();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(1), task).await;
}

#[tokio::test]
async fn enrich_show_full_chunks_large_episode_sets() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
    let t = test_support::now_secs();
    let show = test_support::insert_tv_show(
        &db.handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Long Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    let season = test_support::insert_tv_season(
        &db.handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    let total = SHOW_ENRICH_CHUNK_EPISODES + 3;
    let mut provider_episodes = Vec::with_capacity(total + 1);
    for n in 1..=total as i64 {
        let path = format!("/long/s01e{n:02}.mkv");
        let _ = insert_episode_item(&db.handle, &lib.id, &season.id, n, &path).await;
        provider_episodes.push(ProviderEpisode {
            season_number: 1,
            episode_number: n,
            name: Some(format!("Episode {n}")),
            provider_id: Some(format!("long-ep-{n}")),
            ..Default::default()
        });
    }
    // One provider-only gap must be written by the final reconciliation.
    provider_episodes.push(ProviderEpisode {
        season_number: 1,
        episode_number: 999,
        name: Some("Missing Locally".into()),
        provider_id: Some("long-ep-999".into()),
        ..Default::default()
    });
    // A stale gap from a previous run must be removed atomically by finish.
    sqlx::query(
        "INSERT INTO show_provider_episode_gaps \
             (show_id, season_number, episode_number, name, provider, updated_at) \
         VALUES (?1, 9, 9, 'Stale', 'stub', ?2)",
    )
    .bind(show.id.as_str())
    .bind(t)
    .execute(&db.pool)
    .await
    .expect("insert stale gap");

    let metadata = ProviderMetadata {
        provider_id: "long-show".into(),
        title: "Long Show".into(),
        provider: "stub".into(),
        media_type: ProviderMediaType::Tv,
        seasons: vec![ProviderSeason {
            season_number: 1,
            episode_count: Some(total as i64 + 1),
            provider_id: Some("long-season".into()),
            episodes: provider_episodes,
            ..Default::default()
        }],
        ..Default::default()
    };

    let result = db
        .handle
        .enrich_show_full(show.id.clone(), lib.id.clone(), metadata, false)
        .await
        .expect("chunked enrichment succeeds");
    assert_eq!(result.shows_updated, 1);
    assert_eq!(result.seasons_updated, 1);
    assert_eq!(result.episodes_written, total as u64);

    let written: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM media_metadata mm \
         JOIN media_items mi ON mi.id = mm.media_item_id \
         WHERE mi.season_id = ?1",
    )
    .bind(season.id.as_str())
    .fetch_one(&db.pool)
    .await
    .expect("count episode metadata");
    assert_eq!(written, total as i64);

    let gaps: Vec<(i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT season_number, episode_number, name \
         FROM show_provider_episode_gaps WHERE show_id = ?1 \
         ORDER BY season_number, episode_number",
    )
    .bind(show.id.as_str())
    .fetch_all(&db.pool)
    .await
    .expect("query gaps after finish");
    assert_eq!(
        gaps,
        vec![(1, 999, Some("Missing Locally".to_owned()))],
        "finish must replace stale gaps with the current provider-gap set"
    );
}

#[tokio::test]
async fn replacement_fences_file_drift_and_bounds_sparse_show_checkpoint_delay() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(&db.handle, &lib.id, "Sparse", None).await;
    let season = test_support::seed_tv_season(&db.handle, &show.id, 1).await;
    let first = insert_episode_item(&db.handle, &lib.id, &season.id, 1, "/tv/S01E01.mkv").await;
    let user = test_support::seed_user(&db.handle, "viewer", false).await;
    let state =
        test_support::seed_playback_state(&db.handle, &db.pool, &user.id, &first, 1., 100.).await;
    let inspect = || async {
        crate::models::media_item::find_by_show_id(&db.pool, show.id.clone())
            .await
            .unwrap()
            .into_iter()
            .map(|item| {
                (
                    item.id,
                    CheckedEpisode {
                        path: item.path,
                        season_id: item.season_id,
                        number: item.episode_number,
                        protected: false,
                    },
                )
            })
            .collect::<CheckedEpisodes>()
    };
    let enqueue = |writer: WriteActorHandle, checked, metadata, reply| {
        let show_id = show.id.clone();
        let library_id = lib.id.clone();
        async move {
            writer
                .send_low(WriteCommand::ReplaceShowMatch {
                    lease: writer
                        .match_ticket(show_id.as_str())
                        .await
                        .commit()
                        .await
                        .unwrap(),
                    show_id,
                    library_id,
                    checked,
                    metadata,
                    reply,
                })
                .await
                .unwrap();
        }
    };
    let stale = inspect().await;
    for n in 2..=400 {
        insert_episode_item(&db.handle, &lib.id, &season.id, n, &format!("/tv/{n}.mkv")).await;
    }
    let mut renamed = inspect().await;
    renamed.get_mut(&first).unwrap().path = "/old/path.mkv".into();
    for files in [stale, renamed] {
        let (reply, result) = oneshot::channel();
        enqueue(db.handle.clone(), files, ProviderMetadata::default(), reply).await;
        let error = result.await.unwrap().unwrap_err();
        assert!(error.to_string().contains("Show files changed"), "{error}");
    }
    let snapshot = || ProviderMetadata {
        title: "Replacement".into(),
        provider: "stub".into(),
        provider_id: "sparse".into(),
        media_type: ProviderMediaType::Tv,
        cast: (1..=15)
            .map(|n| ProviderCastMember {
                name: format!("Actor {n}"),
                provider_id: Some(format!("actor-{n}")),
                character: Some(format!("Role {n}")),
                image_url: None,
                order: Some(n),
                remote_ids: vec![],
                translations: vec![],
            })
            .collect(),
        seasons: vec![ProviderSeason {
            season_number: 1,
            episodes: (1..=5000)
                .map(|n| ProviderEpisode {
                    season_number: 1,
                    episode_number: n,
                    name: Some(format!("Episode {n}")),
                    provider_id: Some(format!("ep-{n}")),
                    translations: vec![ProviderTranslation {
                        language: "fr".into(),
                        field: "title".into(),
                        value: format!("Titre {n}"),
                    }],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }],
        ..Default::default()
    };
    // Hold the writer lock so the checkpoint queues behind an already
    // selected replacement, regardless of high-lane scheduling.
    let mut lock = db.pool.begin().await.unwrap();
    sqlx::query("UPDATE tv_shows SET title=title WHERE id=?")
        .bind(&show.id)
        .execute(&mut *lock)
        .await
        .unwrap();
    let (reply, result) = oneshot::channel();
    enqueue(db.handle.clone(), inspect().await, snapshot(), reply).await;
    while db.handle.queued_low_writes() != 0 {
        tokio::task::yield_now().await;
    }
    let mut checkpoints = Vec::new();
    for position in 2..=9 {
        let (reply, checkpoint) = oneshot::channel();
        db.handle
            .send_high(WriteCommand::GenericUpdate {
                table: TableName::PlaybackState,
                set_columns: vec!["position_seconds"],
                set_values: vec![SqlValue::real(f64::from(position))],
                filter_columns: vec!["id"],
                filter_values: vec![SqlValue::text(state.id.as_str())],
                reply,
            })
            .await
            .unwrap();
        checkpoints.push(checkpoint);
    }
    let start = std::time::Instant::now();
    lock.rollback().await.unwrap();
    assert_eq!(result.await.unwrap().unwrap().episodes_written, 400);
    let elapsed = start.elapsed();
    let mut latencies = Vec::new();
    for checkpoint in checkpoints {
        assert_eq!(checkpoint.await.unwrap().unwrap(), 1);
        latencies.push(start.elapsed());
    }
    eprintln!(
        "400 local / 5000 provider episodes, 15 cast, translated: commit {elapsed:?}, queued high checkpoints {latencies:?}"
    );
    let saved = crate::models::playback_state::find_by_user_and_item(&db.pool, user.id, first)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.position_seconds, 9.);
    let gaps: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM show_provider_episode_gaps WHERE show_id=?")
            .bind(&show.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(gaps, 4600);

    // Simulate 850 ms elapsed halfway through a dense one-second Apply.
    // SQLite's update hook observes real writes, not timing or poll counts.
    let (mut actor, writer) = WriteActor::new_with_timeout(&db.db_path(), Duration::from_secs(1))
        .await
        .unwrap();
    let (halfway, reached) = oneshot::channel();
    let mut halfway = Some(halfway);
    let mut written = 0;
    actor
        .conn
        .lock_handle()
        .await
        .unwrap()
        .set_update_hook(move |event| {
            if event.table == "provider_ids"
                && matches!(event.operation, sqlx::sqlite::SqliteOperation::Insert)
            {
                written += 1;
                if written == 200
                    && let Some(signal) = halfway.take()
                {
                    let _ = signal.send(());
                }
            }
        });
    let mut dense = snapshot();
    dense.seasons[0].episodes.truncate(400);
    dense.provider_id = "dense".into();
    dense.title = "Should roll back".into();
    for ep in &mut dense.seasons[0].episodes {
        ep.name = Some("Should roll back".into());
    }
    let old =
        crate::models::media_metadata::find_by_media_item_id(&db.pool, state.media_item_id.clone())
            .await
            .unwrap();
    let generation = writer.match_ticket(show.id.as_str()).await;
    let (reply, mut result) = oneshot::channel();
    enqueue(writer.clone(), inspect().await, dense, reply).await;
    tokio::time::pause();
    let worker = actor.spawn();
    // Keep virtual time stationary while SQLite runs on its own thread.
    tokio::select! {
        signal = reached => signal.unwrap(),
        outcome = &mut result => panic!("replacement finished before episode checkpoint: {outcome:?}"),
        () = async { loop { tokio::task::yield_now().await; } } => unreachable!(),
    }
    tokio::time::advance(Duration::from_millis(850)).await;
    tokio::time::resume();
    let err = result.await.unwrap().unwrap_err();
    assert!(err.to_string().contains("writer budget"), "{err}");
    assert!(generation.commit().await.is_ok());
    assert_eq!(
        tv_show::find_by_id(&db.pool, show.id.clone())
            .await
            .unwrap()
            .provider_id
            .as_deref(),
        Some("sparse")
    );
    assert_eq!(
        crate::models::media_metadata::find_by_media_item_id(&db.pool, state.media_item_id.clone())
            .await
            .unwrap(),
        old
    );
    let checkpoint = test_support::seed_playback_state(
        &writer,
        &db.pool,
        &state.user_id,
        &state.media_item_id,
        50.,
        100.,
    )
    .await;
    assert_eq!(checkpoint.position_seconds, 50.);
    assert!(writer.health().is_healthy());
    writer.shutdown();
    worker.await.unwrap();

    // An actor timeout under lock contention must not advance the generation
    // or mutate a committed target.
    let (actor, writer) = WriteActor::new_with_timeout(&db.db_path(), Duration::from_millis(25))
        .await
        .unwrap();
    let worker = actor.spawn();
    let mut lock = db.pool.begin().await.unwrap();
    sqlx::query("UPDATE tv_shows SET title=title WHERE id=?")
        .bind(&show.id)
        .execute(&mut *lock)
        .await
        .unwrap();
    let ticket = writer.match_ticket(show.id.as_str()).await;
    let (reply, result) = oneshot::channel();
    enqueue(
        writer.clone(),
        inspect().await,
        ProviderMetadata::default(),
        reply,
    )
    .await;
    let failed = result.await.unwrap();
    assert!(matches!(failed, Err(WriteError::TimedOut)));
    lock.rollback().await.unwrap();
    worker.await.unwrap();
    assert!(!writer.health().is_healthy());
    assert!(ticket.commit().await.is_ok());
    assert_eq!(
        tv_show::find_by_id(&db.pool, show.id).await.unwrap().title,
        "Replacement"
    );
}

#[tokio::test]
async fn replacement_rolls_back_after_late_gap_failure_and_retries_the_entire_show() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(&db.handle, &lib.id, "The Office", None).await;
    let season = test_support::seed_tv_season(&db.handle, &show.id, 1).await;
    let first = insert_episode_item(&db.handle, &lib.id, &season.id, 1, "/office/1.mkv").await;
    let count = 10 * SHOW_ENRICH_CHUNK_EPISODES + 1;
    for n in 2..=count {
        insert_episode_item(
            &db.handle,
            &lib.id,
            &season.id,
            n as i64,
            &format!("/office/{n}.mkv"),
        )
        .await;
    }
    let snapshot = |key: &str| ProviderMetadata {
        title: "The Office".into(),
        provider_id: key.into(),
        provider: "stub".into(),
        media_type: ProviderMediaType::Tv,
        cast: (0..10)
            .map(|n| ProviderCastMember {
                name: format!("Actor {n}"),
                provider_id: Some(format!("{key}-actor-{n}")),
                character: Some(format!("Character {n}")),
                image_url: None,
                order: Some(n),
                remote_ids: vec![],
                translations: vec![],
            })
            .collect(),
        seasons: vec![ProviderSeason {
            season_number: 1,
            episodes: (1..=count + 1)
                .map(|n| ProviderEpisode {
                    season_number: 1,
                    episode_number: n as i64,
                    name: Some(format!("{key}-{n}")),
                    provider_id: Some(format!("{key}-ep-{n}")),
                    still_url: Some(format!("https://example.test/{key}-{n}.jpg")),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }],
        ..Default::default()
    };
    // Reproduce the former manual path: refresh changed the title but
    // retained the previous identity and both sets of stills.
    for key in ["uk", "us"] {
        db.handle
            .enrich_show_full(show.id.clone(), lib.id.clone(), snapshot(key), true)
            .await
            .unwrap();
    }
    let stills = || crate::models::media_image::find_by_item_id(&db.pool, first.clone());
    assert_eq!(stills().await.unwrap().len(), 2);
    let old = crate::models::media_metadata::find_by_media_item_id(&db.pool, first.clone())
        .await
        .unwrap();
    assert_eq!(old.title, "us-1");
    sqlx::query(
        "CREATE TRIGGER reject_gap BEFORE INSERT ON show_provider_episode_gaps \
        BEGIN SELECT RAISE(ABORT, 'gap write failed'); END",
    )
    .execute(&db.pool)
    .await
    .unwrap();
    let apply = || async {
        let (reply, result) = oneshot::channel();
        db.handle
            .send_low(WriteCommand::ReplaceShowMatch {
                lease: db
                    .handle
                    .match_ticket(show.id.as_str())
                    .await
                    .commit()
                    .await
                    .unwrap(),
                show_id: show.id.clone(),
                library_id: lib.id.clone(),
                metadata: snapshot("fixed"),
                checked: crate::models::media_item::find_by_show_id(&db.pool, show.id.clone())
                    .await
                    .unwrap()
                    .into_iter()
                    .map(|item| {
                        (
                            item.id,
                            CheckedEpisode {
                                path: item.path,
                                season_id: item.season_id,
                                number: item.episode_number,
                                protected: false,
                            },
                        )
                    })
                    .collect(),
                reply,
            })
            .await
            .unwrap();
        result.await.unwrap()
    };
    assert!(apply().await.is_err());
    assert_eq!(stills().await.unwrap().len(), 2);
    assert_eq!(
        crate::models::media_metadata::find_by_media_item_id(&db.pool, first.clone())
            .await
            .unwrap(),
        old
    );
    assert_eq!(
        tv_show::find_by_id(&db.pool, show.id.clone())
            .await
            .unwrap()
            .provider_id
            .as_deref(),
        Some("us")
    );
    sqlx::query("DROP TRIGGER reject_gap")
        .execute(&db.pool)
        .await
        .unwrap();
    let start = std::time::Instant::now();
    let result = apply().await.unwrap();
    eprintln!(
        "Atomic replacement: {count} local episodes in {:?}",
        start.elapsed()
    );
    assert_eq!(result.episodes_written, count as u64);
    assert!(
        crate::models::media_image::materialize_stored_artwork(
            &db.handle,
            TableName::MediaItemImages,
            first.as_str(),
            "poster",
            "https://example.test/us-1.jpg",
        )
        .await
        .is_err()
    );
    let images = stills().await.unwrap();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].url, "https://example.test/fixed-1.jpg");
}

#[tokio::test]
async fn failed_episode_chunk_preserves_existing_gap_rows() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
    let t = test_support::now_secs();
    let show = test_support::insert_tv_show(
        &db.handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Gap Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");

    sqlx::query(
        "INSERT INTO show_provider_episode_gaps \
             (show_id, season_number, episode_number, name, provider, updated_at) \
         VALUES (?1, 1, 7, 'Old Gap', 'stub', ?2)",
    )
    .bind(show.id.as_str())
    .bind(t)
    .execute(&pool)
    .await
    .expect("insert existing gap");

    let metadata = ProviderMetadata {
        provider_id: "gap-show".into(),
        title: "Gap Show".into(),
        provider: "stub".into(),
        media_type: ProviderMediaType::Tv,
        seasons: vec![ProviderSeason {
            season_number: 1,
            episode_count: Some(1),
            provider_id: Some("gap-season".into()),
            episodes: vec![ProviderEpisode {
                season_number: 1,
                episode_number: 1,
                name: Some("New Episode".into()),
                provider_id: Some("gap-ep-1".into()),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };

    let (mut actor, _actor_handle) = WriteActor::new(&db.db_path())
        .await
        .expect("actor connection");
    let started = actor
        .execute_enrich_show_start(show.id.clone(), &metadata, false)
        .await
        .expect("start show enrichment");
    assert_eq!(started.shows_updated, 1);
    let gaps_after_start: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM show_provider_episode_gaps WHERE show_id = ?1")
            .bind(show.id.as_str())
            .fetch_one(&pool)
            .await
            .expect("count gaps after start");
    assert_eq!(
        gaps_after_start, 1,
        "start must not clear gap rows before chunks finish"
    );

    let failed = actor
        .execute_enrich_show_episodes(
            show.id.clone(),
            lib.id.clone(),
            &metadata,
            &[ShowEpisodeRef {
                season_index: 99,
                episode_index: 0,
            }],
            false,
            None,
        )
        .await;
    assert!(failed.is_err(), "invalid chunk reference must fail");

    let gaps: Vec<(i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT season_number, episode_number, name \
         FROM show_provider_episode_gaps WHERE show_id = ?1",
    )
    .bind(show.id.as_str())
    .fetch_all(&pool)
    .await
    .expect("query gaps after failed chunk");
    assert_eq!(
        gaps,
        vec![(1, 7, Some("Old Gap".to_owned()))],
        "a failed chunk before finish must leave all previous gap rows intact"
    );
}

#[tokio::test]
async fn write_actor_lanes_are_bounded() {
    let (_actor, handle) = new_test_actor().await;
    assert_eq!(
        handle.high_prio.max_capacity(),
        super::HIGH_PRIORITY_CAPACITY,
        "high-priority lane must be bounded"
    );
    assert_eq!(
        handle.low_prio.max_capacity(),
        super::LOW_PRIORITY_CAPACITY,
        "low-priority lane must be bounded"
    );
}

/// A changed URL must supersede the old `people_images` row (not accumulate
/// beside it, where `find_best_person_kind` keeps serving the stale photo),
/// while an unchanged URL keeps its row id and cached bytes.
#[tokio::test]
async fn reconcile_people_headshots_replace_stale_urls() {
    let (mut actor, _handle) = new_test_actor().await;

    let members = |url: Option<&'static str>| -> Vec<PersonMember<'static>> {
        vec![("Keanu Reeves", Some("tmdb-6384"), url, &[])]
    };

    // Harvest 1: person created WITH a headshot.
    let ids = actor
        .reconcile_people("tmdb", &members(Some("https://img.example/a.jpg")))
        .await
        .unwrap();
    let person_id = ids[0].to_string();
    let (count, url, fast_path) = sqlx::query_as::<_, (i64, String, String)>(
        "SELECT COUNT(*), pi.url, p.headshot_url \
                 FROM people_images pi JOIN people p ON p.id = pi.person_id \
                 WHERE pi.person_id = ?1 AND pi.kind = 'headshot'",
    )
    .bind(&person_id)
    .fetch_one(&mut actor.conn)
    .await
    .unwrap();
    assert_eq!(
        (count, url.as_str(), fast_path.as_str()),
        (1, "https://img.example/a.jpg", "https://img.example/a.jpg")
    );
    let first_row_id: String = sqlx::query_scalar(
        "SELECT id FROM people_images WHERE person_id = ?1 AND kind = 'headshot'",
    )
    .bind(&person_id)
    .fetch_one(&mut actor.conn)
    .await
    .unwrap();

    // Same person, new headshot URL — the old row is pruned.
    actor
        .reconcile_people("tmdb", &members(Some("https://img.example/b.jpg")))
        .await
        .unwrap();
    let (count, url, fast_path) = sqlx::query_as::<_, (i64, String, String)>(
        "SELECT COUNT(*), pi.url, p.headshot_url \
                 FROM people_images pi JOIN people p ON p.id = pi.person_id \
                 WHERE pi.person_id = ?1 AND pi.kind = 'headshot'",
    )
    .bind(&person_id)
    .fetch_one(&mut actor.conn)
    .await
    .unwrap();
    assert_eq!(
        (count, url.as_str(), fast_path.as_str()),
        (1, "https://img.example/b.jpg", "https://img.example/b.jpg")
    );
    let second_row_id: String = sqlx::query_scalar(
        "SELECT id FROM people_images WHERE person_id = ?1 AND kind = 'headshot'",
    )
    .bind(&person_id)
    .fetch_one(&mut actor.conn)
    .await
    .unwrap();
    assert_ne!(
        second_row_id, first_row_id,
        "changed URL gets a fresh row after the stale one is pruned"
    );

    // Unchanged URL — the same row id survives (cached bytes preserved).
    actor
        .reconcile_people("tmdb", &members(Some("https://img.example/b.jpg")))
        .await
        .unwrap();
    let (count, row_id) = sqlx::query_as::<_, (i64, String)>(
        "SELECT COUNT(*), id FROM people_images \
             WHERE person_id = ?1 AND kind = 'headshot'",
    )
    .bind(&person_id)
    .fetch_one(&mut actor.conn)
    .await
    .unwrap();
    assert_eq!(count, 1);
    assert_eq!(
        row_id, second_row_id,
        "unchanged URL must not churn the row id"
    );

    // Harvest 4: person loses the headshot — no rows are touched.
    actor
        .reconcile_people("tmdb", &members(None))
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM people_images \
             WHERE person_id = ?1 AND kind = 'headshot'",
    )
    .bind(&person_id)
    .fetch_one(&mut actor.conn)
    .await
    .unwrap();
    assert_eq!(count, 1, "no headshot in harvest keeps the last known row");
}

/// Mirrors the enrichment-service test helper: the episode item only needs a
/// position within its season.
async fn insert_episode_item(
    handle: &WriteActorHandle,
    library_id: &LibraryId,
    season_id: &SeasonId,
    episode_number: i64,
    path: &str,
) -> ItemId {
    let t = test_support::now_secs();
    crate::models::media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(library_id.clone())
            .path(path.to_owned())
            .size(1024)
            .mtime(t)
            .season_id(Some(season_id.clone()))
            .episode_number(Some(episode_number))
            .album_id(None)
            .track_number(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .unwrap(),
    )
    .await
    .expect("insert episode item")
    .id
}

/// Provider numbering differences are reported as gaps, never guessed — even
/// when `absolute_number` would have mapped onto a local position. Only exact
/// `(season, episode)` pairs get metadata.
#[tokio::test]
async fn enrich_show_full_exact_only_records_provider_gaps() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
    let t = test_support::now_secs();

    let show = test_support::insert_tv_show(
        &handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Renumbered Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    let s1 = test_support::insert_tv_season(
        &handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season 1");

    // Local files are flat in season 1 (complete, no gaps) while the provider
    // splits them across seasons 1+2, so sorted positions are S1E1=1..S1E4=4.
    let ep_1a = insert_episode_item(&handle, &lib.id, &s1.id, 1, "/renum/s1e1.mkv").await;
    let ep_1b = insert_episode_item(&handle, &lib.id, &s1.id, 2, "/renum/s1e2.mkv").await;
    let ep_1c = insert_episode_item(&handle, &lib.id, &s1.id, 3, "/renum/s1e3.mkv").await;
    let ep_1d = insert_episode_item(&handle, &lib.id, &s1.id, 4, "/renum/s1e4.mkv").await;

    // S2E1/S2E2 have no exact match but are absolute 3/4; S3E1 (absolute 5)
    // has no local file at all.
    let metadata = ProviderMetadata {
        provider_id: "stub-tv-renum".into(),
        title: "Renumbered Show".into(),
        media_type: ProviderMediaType::Tv,
        provider: "stub".into(),
        seasons: vec![
            ProviderSeason {
                season_number: 1,
                episode_count: Some(2),
                provider_id: Some("stub-season-1".into()),
                episodes: vec![
                    ProviderEpisode {
                        season_number: 1,
                        episode_number: 1,
                        name: Some("Pilot".into()),
                        provider_id: Some("stub-ep-101".into()),
                        absolute_number: Some(1),
                        ..Default::default()
                    },
                    ProviderEpisode {
                        season_number: 1,
                        episode_number: 2,
                        name: Some("The Sequel".into()),
                        provider_id: Some("stub-ep-102".into()),
                        absolute_number: Some(2),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            ProviderSeason {
                season_number: 2,
                episode_count: Some(2),
                provider_id: Some("stub-season-2".into()),
                episodes: vec![
                    ProviderEpisode {
                        season_number: 2,
                        episode_number: 1,
                        name: Some("Arcade".into()),
                        provider_id: Some("stub-ep-201".into()),
                        absolute_number: Some(3),
                        ..Default::default()
                    },
                    ProviderEpisode {
                        season_number: 2,
                        episode_number: 2,
                        name: Some("Boss Fight".into()),
                        provider_id: Some("stub-ep-202".into()),
                        absolute_number: Some(4),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            ProviderSeason {
                season_number: 3,
                episode_count: Some(1),
                provider_id: Some("stub-season-3".into()),
                episodes: vec![ProviderEpisode {
                    season_number: 3,
                    episode_number: 1,
                    name: Some("Missing Locally".into()),
                    provider_id: Some("stub-ep-301".into()),
                    absolute_number: Some(5),
                    ..Default::default()
                }],
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    // Drive the write path directly, as the enrichment service does.
    let (mut actor, _actor_handle) = WriteActor::new(&db.db_path())
        .await
        .expect("actor connection");
    let result = actor
        .execute_enrich_show_full(show.id.clone(), lib.id.clone(), &metadata, false)
        .await
        .expect("enrich_show_full should succeed");

    assert_eq!(result.shows_updated, 1);
    assert_eq!(
        result.seasons_updated, 1,
        "only the local season-1 row exists"
    );
    assert_eq!(
        result.episodes_written, 2,
        "exact matches only — S2E1/S2E2/S3E1 must not be guessed"
    );

    let s1e1 = crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1a.clone())
        .await
        .expect("query S1E1 metadata")
        .expect("S1E1 metadata should be written");
    assert_eq!(s1e1.title, "Pilot");
    let s1e2 = crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1b.clone())
        .await
        .expect("query S1E2 metadata")
        .expect("S1E2 metadata should be written");
    assert_eq!(s1e2.title, "The Sequel");

    for ep in [&ep_1c, &ep_1d] {
        let meta = crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep.clone())
            .await
            .expect("query episode metadata");
        assert!(
            meta.is_none(),
            "non-exact provider numbering must stay unenriched"
        );
    }

    let mut gaps: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT season_number, episode_number FROM show_provider_episode_gaps \
          WHERE show_id = ?1 ORDER BY season_number, episode_number",
    )
    .bind(show.id.as_str())
    .fetch_all(&pool)
    .await
    .expect("query provider gaps");
    gaps.sort_unstable();
    assert_eq!(gaps, vec![(2, 1), (2, 2), (3, 1)]);

    // No provider episode id was written for the unmatched provider episodes.
    let orphan: Vec<(String,)> = sqlx::query_as(
        "SELECT entity_id FROM provider_ids \
             WHERE provider = 'stub' AND provider_key IN ('stub-ep-201','stub-ep-202','stub-ep-301')",
    )
    .fetch_all(&pool)
    .await
    .expect("query skipped provider ids");
    assert!(orphan.is_empty());
}

/// The absolute index is only trustworthy without gaps: with S1E3 missing,
/// position 3 is S1E4, so pairing S2E1 (absolute 3) would write onto the wrong
/// file and the guard must skip instead.
#[tokio::test]
async fn enrich_show_full_absolute_fallback_skips_when_local_sequence_has_gaps() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
    let t = test_support::now_secs();

    let show = test_support::insert_tv_show(
        &handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Gapped Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    let s1 = test_support::insert_tv_season(
        &handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season 1");

    // Local files: S1E1, S1E2, S1E4 — S1E3 is missing (a gap).
    let ep_1a = insert_episode_item(&handle, &lib.id, &s1.id, 1, "/gap/s1e1.mkv").await;
    let ep_1b = insert_episode_item(&handle, &lib.id, &s1.id, 2, "/gap/s1e2.mkv").await;
    let ep_1d = insert_episode_item(&handle, &lib.id, &s1.id, 4, "/gap/s1e4.mkv").await;

    // Provider S1E1/S1E2 match exactly; S2E1 (absolute 3) has no exact
    // match and, without the guard, would land on S1E4 (position 3).
    let metadata = ProviderMetadata {
        provider_id: "stub-tv-gap".into(),
        title: "Gapped Show".into(),
        media_type: ProviderMediaType::Tv,
        provider: "stub".into(),
        seasons: vec![
            ProviderSeason {
                season_number: 1,
                episode_count: Some(2),
                provider_id: Some("stub-season-1".into()),
                episodes: vec![
                    ProviderEpisode {
                        season_number: 1,
                        episode_number: 1,
                        name: Some("Pilot".into()),
                        provider_id: Some("stub-ep-101".into()),
                        absolute_number: Some(1),
                        ..Default::default()
                    },
                    ProviderEpisode {
                        season_number: 1,
                        episode_number: 2,
                        name: Some("The Sequel".into()),
                        provider_id: Some("stub-ep-102".into()),
                        absolute_number: Some(2),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            ProviderSeason {
                season_number: 2,
                episode_count: Some(1),
                provider_id: Some("stub-season-2".into()),
                episodes: vec![ProviderEpisode {
                    season_number: 2,
                    episode_number: 1,
                    name: Some("Arcade".into()),
                    provider_id: Some("stub-ep-201".into()),
                    absolute_number: Some(3),
                    ..Default::default()
                }],
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let (mut actor, _actor_handle) = WriteActor::new(&db.db_path())
        .await
        .expect("actor connection");
    let result = actor
        .execute_enrich_show_full(show.id.clone(), lib.id.clone(), &metadata, false)
        .await
        .expect("enrich_show_full should succeed");

    assert_eq!(
        result.episodes_written, 2,
        "exact matches only — the gapped absolute index must not pair S2E1 onto S1E4"
    );

    let s1e1 = crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1a.clone())
        .await
        .expect("query S1E1 metadata")
        .expect("S1E1 metadata should be written");
    assert_eq!(s1e1.title, "Pilot");
    let s1e2 = crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1b.clone())
        .await
        .expect("query S1E2 metadata")
        .expect("S1E2 metadata should be written");
    assert_eq!(s1e2.title, "The Sequel");

    // S1E4 stays unenriched (the guard prevented the wrong write).
    let s1e4 = crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1d.clone())
        .await
        .expect("query S1E4 metadata");
    assert!(
        s1e4.is_none(),
        "S1E4 must stay unenriched when the local sequence has a gap"
    );

    let orphan: Vec<(String,)> = sqlx::query_as(
        "SELECT entity_id FROM provider_ids \
             WHERE provider = 'stub' AND provider_key = 'stub-ep-201'",
    )
    .fetch_all(&pool)
    .await
    .expect("query skipped provider id");
    assert!(
        orphan.is_empty(),
        "S2E1 must be skipped (D3), never registered, when the index is untrustworthy"
    );
}

/// Season-0 specials are excluded from the absolute sequence: with
/// `S0E1, S0E2, S1E1..S1E3` absolute 4 would otherwise map onto S1E2 and
/// overwrite a regular episode's metadata.
#[tokio::test]
async fn enrich_show_full_absolute_fallback_never_maps_onto_specials() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
    let t = test_support::now_secs();

    let show = test_support::insert_tv_show(
        &handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Specials Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    let s0 = test_support::insert_tv_season(
        &handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 0,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert specials season");
    let s1 = test_support::insert_tv_season(
        &handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season 1");

    // Two specials plus three regular episodes, both runs complete, so only the
    // specials exclusion keeps the index honest.
    insert_episode_item(&handle, &lib.id, &s0.id, 1, "/specials/s0e1.mkv").await;
    insert_episode_item(&handle, &lib.id, &s0.id, 2, "/specials/s0e2.mkv").await;
    let ep_1a = insert_episode_item(&handle, &lib.id, &s1.id, 1, "/specials/s1e1.mkv").await;
    let ep_1b = insert_episode_item(&handle, &lib.id, &s1.id, 2, "/specials/s1e2.mkv").await;
    insert_episode_item(&handle, &lib.id, &s1.id, 3, "/specials/s1e3.mkv").await;

    // S2E1 is absolute 4 but the regular-only sequence has only 3 entries, so
    // it is out of range and must be skipped rather than mapped onto S1E2.
    let metadata = ProviderMetadata {
        provider_id: "stub-tv-specials".into(),
        title: "Specials Show".into(),
        media_type: ProviderMediaType::Tv,
        provider: "stub".into(),
        seasons: vec![
            ProviderSeason {
                season_number: 1,
                episode_count: Some(2),
                provider_id: Some("stub-season-1".into()),
                episodes: vec![
                    ProviderEpisode {
                        season_number: 1,
                        episode_number: 1,
                        name: Some("Pilot".into()),
                        provider_id: Some("stub-ep-101".into()),
                        absolute_number: Some(1),
                        ..Default::default()
                    },
                    ProviderEpisode {
                        season_number: 1,
                        episode_number: 2,
                        name: Some("The Sequel".into()),
                        provider_id: Some("stub-ep-102".into()),
                        absolute_number: Some(2),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            ProviderSeason {
                season_number: 2,
                episode_count: Some(1),
                provider_id: Some("stub-season-2".into()),
                episodes: vec![ProviderEpisode {
                    season_number: 2,
                    episode_number: 1,
                    name: Some("Arcade".into()),
                    provider_id: Some("stub-ep-201".into()),
                    absolute_number: Some(4),
                    ..Default::default()
                }],
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let (mut actor, _actor_handle) = WriteActor::new(&db.db_path())
        .await
        .expect("actor connection");
    let result = actor
        .execute_enrich_show_full(show.id.clone(), lib.id.clone(), &metadata, false)
        .await
        .expect("enrich_show_full should succeed");

    assert_eq!(
        result.episodes_written, 2,
        "exact matches only — specials must not shift the absolute index"
    );

    // S1E1 kept its own exact match.
    let s1e1 = crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1a.clone())
        .await
        .expect("query S1E1 metadata")
        .expect("S1E1 metadata should be written");
    assert_eq!(s1e1.title, "Pilot");

    // S1E2 keeps its exact match, not the provider's S2E1 entry the raw index
    // would have pointed at.
    let s1e2 = crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1b.clone())
        .await
        .expect("query S1E2 metadata")
        .expect("S1E2 metadata should be written");
    assert_eq!(s1e2.title, "The Sequel");
    assert_ne!(s1e2.title, "Arcade");

    let orphan: Vec<(String,)> = sqlx::query_as(
        "SELECT entity_id FROM provider_ids \
             WHERE provider = 'stub' AND provider_key = 'stub-ep-201'",
    )
    .fetch_all(&pool)
    .await
    .expect("query skipped provider id");
    assert!(
        orphan.is_empty(),
        "S2E1 must be skipped (D3) when its absolute position is out of the regular range"
    );
}
