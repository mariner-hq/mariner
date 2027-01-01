use super::*;
use crate::{test_support, write_actor::WriteActor};
use sqlx::SqlitePool;
use std::collections::{BTreeMap, BTreeSet};

// Exclude only known unrelated tables, never an open-ended naming pattern:
// polymorphic owners need not have an FK or a conventional owner column.
const OUTSIDE: &str = "_sqlx_migrations activity_feed app_settings backups collections devices
    duplicate_resolutions installation_state job_runs jobs libraries profile_preferences profiles scheduled_tasks
    sessions smart_playlists task_runs theme_state themes user_libraries users webhook_configs";

// Table-valued PRAGMAs inspect the migrated test DB, including generated fields
// and virtual tables. FTS shadow storage belongs to SQLite, not the application.
async fn coverage(pool: &SqlitePool) -> BTreeSet<String> {
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT t.name, c.name FROM pragma_table_list t JOIN pragma_table_xinfo(t.name) c
         WHERE t.schema='main' AND t.type IN ('table','virtual') AND t.name NOT GLOB 'sqlite_*'",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut schema = BTreeMap::<String, BTreeSet<String>>::new();
    for (table, column) in rows {
        schema.entry(table).or_default().insert(column);
    }
    let mut errors = BTreeSet::new();
    for &(table, rule) in POLICY {
        let Some(mut columns) = schema.remove(table) else {
            errors.insert(format!("missing or duplicate table: {table}"));
            continue;
        };
        match rule {
            Reset { key, fields, .. } => {
                assert!(columns.contains(key), "missing owner {table}.{key}");
                for (_, group) in fields {
                    for column in group.split_ascii_whitespace() {
                        if !columns.remove(column) {
                            errors.insert(format!("missing or duplicate field: {table}.{column}"));
                        }
                    }
                }
                errors.extend(
                    columns
                        .into_iter()
                        .map(|column| format!("unclassified field: {table}.{column}")),
                );
            }
            Links(key) | Artwork(key) => {
                let parent = match key {
                    "show_id" => "tv_shows",
                    "season_id" => "tv_seasons",
                    "media_item_id" => "media_items",
                    _ => panic!("unknown owner {table}.{key}"),
                };
                let actual = sqlx::query_scalar::<_, String>(
                    "SELECT \"table\" FROM pragma_foreign_key_list(?)
                     WHERE \"from\"=? AND \"to\"='id'",
                )
                .bind(table)
                .bind(key)
                .fetch_one(pool)
                .await
                .unwrap();
                assert_eq!(actual, parent, "{table}.{key}");
            }
            Registry => assert!(
                columns.contains("entity_type") && columns.contains("entity_id"),
                "{table}"
            ),
            Manual | FileData | Shared | UserState | Derived => {}
        }
    }
    // An existing unrelated table can acquire an owner just as a new
    // table can. Refuse an exclusion that now points at a match.
    let references = sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT t.name FROM pragma_table_list t JOIN pragma_foreign_key_list(t.name) fk
         WHERE t.schema='main' AND fk.\"table\" IN
         ('tv_shows','tv_seasons','media_items','media_metadata')",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    for table in OUTSIDE.split_ascii_whitespace() {
        if references.iter().any(|name| name == table)
            || schema.get(table).is_some_and(|columns| {
                [
                    "entity_id",
                    "media_item_id",
                    "season_id",
                    "show_id",
                    "item_id",
                ]
                .iter()
                .any(|name| columns.contains(*name))
            })
        {
            errors.insert(format!("excluded owner: {table}"));
        }
        assert!(
            schema.remove(table).is_some(),
            "missing or duplicate exclusion: {table}"
        );
    }
    errors.extend(
        schema
            .into_keys()
            .map(|table| format!("unclassified table: {table}")),
    );
    errors
}

#[tokio::test]
async fn migrated_schema_requires_an_exact_ownership_decision() {
    let db = test_support::test_db().await;
    assert_eq!(coverage(&db.pool).await, BTreeSet::new());
    // Exercise the guard itself, not just today's policy. Include a relation
    // without an FK, as well as a generated column omitted by table_info.
    sqlx::raw_sql(
        "ALTER TABLE media_metadata ADD COLUMN unreviewed TEXT;
         ALTER TABLE media_items ADD COLUMN unreviewed TEXT;
         ALTER TABLE tv_shows ADD COLUMN unreviewed TEXT GENERATED ALWAYS AS (title) VIRTUAL;
         ALTER TABLE tv_seasons ADD COLUMN unreviewed TEXT;
         ALTER TABLE collections ADD COLUMN reference TEXT REFERENCES media_items(id);
         CREATE TABLE extra_cast (media_item_id TEXT REFERENCES media_items(id));
         CREATE TABLE external_facts (subject TEXT, value TEXT);",
    )
    .execute(&db.pool)
    .await
    .unwrap();
    assert_eq!(
        coverage(&db.pool).await,
        BTreeSet::from([
            "unclassified field: media_metadata.unreviewed".into(),
            "unclassified field: media_items.unreviewed".into(),
            "unclassified field: tv_shows.unreviewed".into(),
            "unclassified field: tv_seasons.unreviewed".into(),
            "unclassified table: extra_cast".into(),
            "unclassified table: external_facts".into(),
            "excluded owner: collections".into(),
        ])
    );
}

#[tokio::test]
async fn production_cleanup_resets_populated_fields_before_any_upsert() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(&db.handle, &lib.id, "Old", None).await;
    let season = test_support::seed_tv_season(&db.handle, &show.id, 3).await;
    let item = test_support::seed_media_item(&db.handle, &lib.id, "/tv/S03E01.mkv").await;
    test_support::seed_media_metadata(&db.handle, &item.id, "Old").await;
    let (mut actor, _handle) = WriteActor::new(&db.db_path()).await.unwrap();
    // Seed *every* nullable provider/score field, even legacy fields the
    // current adapters no longer populate. Do not rely on an upsert to clear
    // evidence: same-provider partial refresh may merge with the existing row.
    for (table, target, id, fields) in [
        ("tv_shows", Target::Show, show.id.as_str(), SHOW),
        ("tv_seasons", Target::Season, season.id.as_str(), SEASON),
        (
            "media_metadata",
            Target::Item(&LibraryType::Tv),
            item.id.as_str(),
            METADATA,
        ),
        (
            "media_metadata",
            Target::Item(&LibraryType::Movie),
            item.id.as_str(),
            METADATA,
        ),
    ] {
        let mut seed = Vec::new();
        let mut expected = Vec::new();
        let mut preserved = Vec::new();
        for &(field, group) in fields {
            for name in group.split_ascii_whitespace() {
                match field {
                    Provider | DerivedScore => {
                        seed.push(format!("{name}=42"));
                        expected.push(format!("{name} IS NULL"));
                    }
                    Title => {
                        seed.push(format!("{name}='Old'"));
                        expected.push(format!("{name}=''"));
                    }
                    Review => {
                        seed.push(format!("{name}=0"));
                        expected.push(format!("{name}=1"));
                    }
                    File | Stable => preserved.push(name),
                    MusicLink => unreachable!(),
                }
            }
        }
        QueryBuilder::<Sqlite>::new(format!("UPDATE {table} SET {}", seed.join(",")))
            .build()
            .execute(&mut actor.conn)
            .await
            .unwrap();
        let snapshot = || {
            QueryBuilder::<Sqlite>::new(format!(
                "SELECT json_array({}) FROM {table}",
                preserved.join(",")
            ))
        };
        let before = snapshot()
            .build_query_scalar::<String>()
            .fetch_one(&mut actor.conn)
            .await
            .unwrap();
        actor.clear_match(target, &[id]).await.unwrap();
        let cleared =
            QueryBuilder::<Sqlite>::new(format!("SELECT {} FROM {table}", expected.join(" AND ")))
                .build_query_scalar::<bool>()
                .fetch_one(&mut actor.conn)
                .await
                .unwrap();
        assert!(cleared, "{table} retained provider fields");
        let after = snapshot()
            .build_query_scalar::<String>()
            .fetch_one(&mut actor.conn)
            .await
            .unwrap();
        assert_eq!(before, after, "{table} lost local fields");
    }
}

#[tokio::test]
async fn music_detaches_only_the_album_link_and_keeps_file_coordinates() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;
    let album = test_support::seed_album(&db.handle, "Original").await;
    let mut item = test_support::seed_media_item_with(
        &db.handle,
        &lib.id,
        "/music/07.flac",
        test_support::SeedMediaItemOptions {
            album_id: Some(album.id.clone()),
            track_number: Some(7),
            ..Default::default()
        },
    )
    .await;
    let (mut actor, _handle) = WriteActor::new(&db.db_path()).await.unwrap();
    actor
        .clear_match(Target::Item(&LibraryType::Music), &[item.id.as_str()])
        .await
        .unwrap();
    item.album_id = None;
    assert_eq!(
        crate::models::media_item::find_by_id(&db.pool, item.id.clone())
            .await
            .unwrap(),
        item
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM albums WHERE id=?")
            .bind(album.id)
            .fetch_one(&db.pool)
            .await
            .unwrap(),
        1
    );
}
