use super::*;
use crate::test_support;
use mariner_types::providers::{ProviderMediaType, ProviderSeason};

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
    // Drop all handles — the actor isn't spawned so no processing, but
    // the channel persists until both ends are dropped. The test just
    // verifies no panics during construction and send.
}

/// D3: with per-command savepoints, a failure in one command does NOT
/// affect unrelated commands in the same batch.
#[tokio::test]
async fn batch_savepoint_isolates_failures() {
    let (mut actor, handle) = new_test_actor().await;

    // Send both commands before spawning so they land in the same batch.
    // First command: valid insert.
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

    // Second command: same id → UNIQUE constraint violation.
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

/// The account and its profile are written inside one per-command
/// savepoint, so a profile failure must undo the account insert. This
/// pins the "no account without a profile" invariant against a future
/// refactor that splits the two INSERTs out of the savepoint.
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
            user: NewUser {
                username: "ghost".to_owned(),
                password_hash: "hash".to_owned(),
                display_name: Some("Ghost".to_owned()),
                is_admin: false,
                created_at: now,
                updated_at: now,
            },
            // Reusing the existing profile id forces the profile INSERT to
            // fail after the account INSERT has already run.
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

/// D1: high-priority command executes before low-priority in the same
/// tick. Uses a shared unique key: both commands insert the same id —
/// whichever executes first succeeds, the second hits a UNIQUE conflict.
/// Since drain fills high_prio before low_prio, the high-prio command
/// must be first in the batch and therefore succeed.
#[tokio::test]
async fn priority_ordering_high_executes_before_low() {
    let (mut actor, handle) = new_test_actor().await;

    // Send low-prio first (it sits in the channel).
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

    // Then send high-prio with the SAME id.
    // drain pulls high_prio first → high-prio is earlier in batch.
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

/// D5: a panic in one command handler does NOT kill the actor —
/// subsequent batches still process successfully.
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

    // The actor must still be alive — send a normal command.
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

/// D5: a panic in one command does NOT affect other commands in the
/// same batch. cmd1 succeeds, cmd2 panics → cmd1's work is committed,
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

/// D4-adjacent: GenericInsert produces a correct row in the database.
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

/// D4-adjacent: GenericDelete removes a row.
#[tokio::test]
async fn generic_delete_removes_row() {
    let (mut actor, handle) = new_test_actor().await;

    // Insert a row first (outside the batch, directly on the connection).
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

/// / genre dedup: two providers spelling the same genre
/// differently ("Science Fiction" vs "Science-Fiction") reconcile to ONE
/// `genres` row via the normalized-name fallback, and both provider ids
/// are recorded on it — so later id-first lookups chain to the same row.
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

async fn new_test_actor() -> (WriteActor, WriteActorHandle) {
    let conn = SqliteConnectOptions::new()
        .filename(":memory:")
        .create_if_missing(true)
        .pragma("journal_mode", "WAL")
        .pragma("synchronous", "NORMAL")
        .connect()
        .await
        .expect("in-memory actor connection");

    let (mut actor, handle) = {
        let (high_tx, high_rx) = mpsc::channel(super::HIGH_PRIORITY_CAPACITY);
        let (low_tx, low_rx) = mpsc::channel(super::LOW_PRIORITY_CAPACITY);

        let shutdown = tokio_util::sync::CancellationToken::new();
        let h = WriteActorHandle {
            high_prio: high_tx,
            low_prio: low_tx,
            shutdown: shutdown.clone(),
        };

        let a = WriteActor {
            high_prio: high_rx,
            low_prio: low_rx,
            shutdown,
            conn,
        };

        (a, h)
    };

    // Create minimal schema for tests.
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

    // A second table for priority/atomicity tests.
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS test_counter (
                id TEXT PRIMARY KEY,
                value INTEGER NOT NULL
            )",
    )
    .execute(&mut actor.conn)
    .await
    .expect("create test_counter table");

    // Tables the genre/company reconcile paths write through (mirrors the
    // real migrations): `genres` + its tag join, and the polymorphic
    // `provider_ids` registry (UNIQUE triplet drives the ON CONFLICT
    // upsert in insert_entity_provider_ids).
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS genres (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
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
    // Tables the people-reconcile path writes through (mirrors the real
    // migrations 20260731000002 + 20260827000002): `people` and its
    // headshot `people_images` cache rows.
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
    let task = actor.spawn();
    handle.shutdown();
    tokio::time::timeout(std::time::Duration::from_secs(2), task)
        .await
        .expect("actor exits after shutdown")
        .expect("actor task joins");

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

/// Headshot rows are replace-per-person: a changed URL must supersede the
/// old `people_images` row (not accumulate beside it, where
/// `find_best_person_kind` keeps serving the stale photo), while an
/// unchanged URL keeps its row id + cached bytes. `people.headshot_url`
/// (the DTO fast-path) and the headshot route must agree at every step.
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

    // Harvest 2: same person, NEW headshot URL — the old row is pruned.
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

    // Harvest 3: unchanged URL — same row id survives (cache preserved).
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

    // Harvest 4: person loses the headshot — no rows are touched, but a
    // later re-appearance must not resurrect a stale URL either.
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

/// Insert an episode media-item linked to a season (mirrors the
/// enrichment-service test helper). The season's row carries the season
/// number; the item only needs a position within it.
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

/// D3-absolute fallback: a provider episode whose `(season_number,
/// episode_number)` has no local file may still correspond to a real local
/// file under the provider's own numbering (season offsets, specials
/// folded into a numbered season,...). TVDb's season-agnostic
/// `absolute_number` maps onto the 1-based position of the sorted local
/// episode sequence, so the metadata lands on the right local file instead
/// of being skipped. Episodes with no local file at all still warn + skip
/// (D3).
#[tokio::test]
async fn enrich_show_full_absolute_number_pairs_renumbered_provider_episode() {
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

    // Local files live flat in season 1 (S1E1..S1E4 — complete, no gaps)
    // while the provider splits the same episodes across seasons 1+2.
    // Sorted local positions: S1E1=1, S1E2=2, S1E3=3, S1E4=4.
    let ep_1a = insert_episode_item(&handle, &lib.id, &s1.id, 1, "/renum/s1e1.mkv").await;
    let ep_1b = insert_episode_item(&handle, &lib.id, &s1.id, 2, "/renum/s1e2.mkv").await;
    let ep_1c = insert_episode_item(&handle, &lib.id, &s1.id, 3, "/renum/s1e3.mkv").await;
    let ep_1d = insert_episode_item(&handle, &lib.id, &s1.id, 4, "/renum/s1e4.mkv").await;

    // Provider S2E1/S2E2 have NO exact local match but ARE the 3rd/4th
    // local episodes (absolute 3/4). Provider S3E1 (absolute 5) has no
    // local file at all → must keep the D3 warn + skip.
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

    // Drive the write path directly (the same code the enrichment service
    // routes through) on a dedicated actor connection to the same file.
    let (mut actor, _actor_handle) = WriteActor::new(&db.db_path())
        .await
        .expect("actor connection");
    let result = actor
        .execute_enrich_show_full(show.id.clone(), lib.id.clone(), &metadata)
        .await
        .expect("enrich_show_full should succeed");

    assert_eq!(result.shows_updated, 1);
    assert_eq!(
        result.seasons_updated, 1,
        "only the local season-1 row exists"
    );
    assert_eq!(
        result.episodes_written, 4,
        "S1E1+S1E2 exact; S2E1→S1E3, S2E2→S1E4 via absolute fallback; S3E1 skipped (D3)"
    );

    // Exact matches landed as usual.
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

    // The renumbered provider episodes landed on the N-th local files.
    let s1e3 = crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1c.clone())
        .await
        .expect("query S1E3 metadata")
        .expect("S1E3 metadata should be written via the absolute fallback");
    assert_eq!(s1e3.title, "Arcade");
    assert_eq!(s1e3.provider.as_deref(), Some("stub"));

    let s1e4 = crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1d.clone())
        .await
        .expect("query S1E4 metadata")
        .expect("S1E4 metadata should be written via the absolute fallback");
    assert_eq!(s1e4.title, "Boss Fight");

    // Provider ids recorded against the fallback-paired local files.
    for (item, key) in [
        (ep_1c.clone(), "stub-ep-201"),
        (ep_1d.clone(), "stub-ep-202"),
    ] {
        let rows = crate::models::provider_id::find_ids_for_entity(
            &pool,
            crate::models::provider_id::ProviderIdEntity::Episode,
            &item.to_string(),
        )
        .await
        .expect("episode provider ids");
        assert!(
            rows.iter()
                .any(|r| r.provider == "stub" && r.provider_key == key),
            "fallback-paired episode {item} should carry provider-id row {key}"
        );
    }

    // The provider episode with no local file at all (S3E1) was skipped:
    // its provider id never reached the registry.
    let orphan: Vec<(String,)> = sqlx::query_as(
        "SELECT entity_id FROM provider_ids \
             WHERE provider = 'stub' AND provider_key = 'stub-ep-301'",
    )
    .fetch_all(&pool)
    .await
    .expect("query skipped provider id");
    assert!(
        orphan.is_empty(),
        "S3E1 has no local file — must be skipped (D3), never registered"
    );
}

/// D3-absolute fallback completeness guard: the 1-based absolute index is
/// only trustworthy when the local episode sequence has no gaps. With a
/// missing S1E3 the sorted position 3 is S1E4, so pairing provider S2E1
/// (absolute 3) onto it would write metadata onto the wrong file — the
/// guard must keep the D3 warn + skip instead.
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
        .execute_enrich_show_full(show.id.clone(), lib.id.clone(), &metadata)
        .await
        .expect("enrich_show_full should succeed");

    assert_eq!(
        result.episodes_written, 2,
        "exact matches only — the gapped absolute index must not pair S2E1 onto S1E4"
    );

    // Exact matches still landed as usual.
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

    // And the skipped provider episode never reached the registry.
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

/// D3-absolute fallback specials guard: season-0 (Specials) episodes are
/// excluded from the absolute sequence. Without the guard, local
/// `S0E1, S0E2, S1E1..S1E3` would make absolute 4 map onto S1E2 — writing
/// the provider's S2E1 metadata onto a regular episode's file. The guard
/// keeps the D3 warn + skip instead.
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

    // Local files: two specials (S0E1, S0E2 — complete) + three regular
    // episodes (S1E1..S1E3 — complete). Both runs are consecutive, so the
    // completeness guard passes; only the specials exclusion keeps the
    // absolute index honest.
    insert_episode_item(&handle, &lib.id, &s0.id, 1, "/specials/s0e1.mkv").await;
    insert_episode_item(&handle, &lib.id, &s0.id, 2, "/specials/s0e2.mkv").await;
    let ep_1a = insert_episode_item(&handle, &lib.id, &s1.id, 1, "/specials/s1e1.mkv").await;
    let ep_1b = insert_episode_item(&handle, &lib.id, &s1.id, 2, "/specials/s1e2.mkv").await;
    insert_episode_item(&handle, &lib.id, &s1.id, 3, "/specials/s1e3.mkv").await;

    // Provider S1E1/S1E2 match exactly; S2E1 (absolute 4) has no exact
    // match. The regular-only sequence has only 3 entries, so absolute 4
    // is out of range — S2E1 must be skipped, never mapped onto S1E2
    // (which is what the raw 4th position would be with specials counted).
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
        .execute_enrich_show_full(show.id.clone(), lib.id.clone(), &metadata)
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

    // S1E2 keeps its own metadata (the exact match), NOT the provider's
    // S2E1 entry the raw index would have pointed at.
    let s1e2 = crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1b.clone())
        .await
        .expect("query S1E2 metadata")
        .expect("S1E2 metadata should be written");
    assert_eq!(s1e2.title, "The Sequel");
    assert_ne!(s1e2.title, "Arcade");

    // The skipped provider episode never reached the registry.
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
