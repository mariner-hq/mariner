//! Tests for the multiprovider id registry (`provider_ids`).
//!
//! Covers the write-actor-backed upsert, the read-side resolution helpers, the
//! delete-for-entity cleanup invariant, and the polymorphic-entity mapping.

use super::*;
use crate::domain::ProviderIdRowId;
use crate::test_support;

fn sample_row(entity_id: &str, provider: &str, provider_key: &str) -> NewProviderId {
    NewProviderId {
        entity_type: ProviderIdEntity::Show,
        entity_id: entity_id.to_owned(),
        provider: provider.to_owned(),
        provider_key: provider_key.to_owned(),
    }
}

#[tokio::test]
async fn upsert_then_resolve_by_key_roundtrips() {
    let db = test_support::test_db().await;
    let entity = ProviderIdRowId::new().to_string();

    upsert_many(&db.handle, &[sample_row(&entity, "tvdb", "tvdb-tv-1396")])
        .await
        .expect("upsert");

    let ids = find_entity_ids_by_key(&db.pool, ProviderIdEntity::Show, "tvdb", "tvdb-tv-1396")
        .await
        .expect("resolve");
    assert_eq!(ids, vec![entity.clone()]);

    // A different key must not match.
    let ids = find_entity_ids_by_key(&db.pool, ProviderIdEntity::Show, "tvdb", "tvdb-tv-9999")
        .await
        .expect("resolve");
    assert!(ids.is_empty());

    // A different entity type must not match (polymorphic discipline).
    let ids = find_entity_ids_by_key(&db.pool, ProviderIdEntity::Person, "tvdb", "tvdb-tv-1396")
        .await
        .expect("resolve");
    assert!(ids.is_empty());
}

#[tokio::test]
async fn upsert_is_idempotent_on_provider_key() {
    let db = test_support::test_db().await;
    let entity = ProviderIdRowId::new().to_string();

    // Insert the same (provider, key) twice — the UNIQUE(entity_type, provider,
    // key) conflict must be absorbed by the upsert, not error.
    upsert_many(&db.handle, &[sample_row(&entity, "imdb", "tt0903747")])
        .await
        .expect("first upsert");
    upsert_many(&db.handle, &[sample_row(&entity, "imdb", "tt0903747")])
        .await
        .expect("second upsert (idempotent)");

    let ids = find_entity_ids_by_key(&db.pool, ProviderIdEntity::Show, "imdb", "tt0903747")
        .await
        .expect("resolve");
    assert_eq!(ids, vec![entity.clone()], "still one row per key");
}

#[tokio::test]
async fn resolve_through_shared_remote_id_reconciles_entities() {
    let db = test_support::test_db().await;
    let entity_a = ProviderIdRowId::new().to_string();

    // The same IMDb id seen from two providers reconciles to the same entity.
    upsert_many(
        &db.handle,
        &[
            sample_row(&entity_a, "tvdb", "tvdb-tv-1396"),
            sample_row(&entity_a, "imdb", "tt0903747"),
        ],
    )
    .await
    .expect("upsert");

    // A second entity that only shares the IMDb id (its own tvdb id differs)
    // must resolve back to the first via the shared id.
    let candidates = vec![
        ("imdb".to_owned(), "tt0903747".to_owned()),
        ("tmdb".to_owned(), "tmdb-tv-1396".to_owned()),
    ];
    let ids = find_entity_ids_by_keys(&db.pool, ProviderIdEntity::Show, &candidates)
        .await
        .expect("resolve by candidates");
    assert!(
        ids.contains(&entity_a),
        "shared IMDb id must reunite the records: {ids:?}"
    );
}

/// H1 regression: provider source names are case-normalized at the registry
/// boundary — TVDb emits `"IMDB"`/`"TheMovieDB.com"` while TMDb emits
/// `"imdb"`/`"tmdb"`. Seeding with the uppercase label must resolve through
/// the lowercase one (the D2 IMDb-first bridge) and vice versa, in both the
/// single-key and batched OR-chain lookups.
#[tokio::test]
async fn provider_source_names_are_case_insensitive_at_the_registry_boundary() {
    let db = test_support::test_db().await;
    let entity = ProviderIdRowId::new().to_string();

    // TVDb-style emission: uppercase source names (the real TVDb payload uses
    // "IMDB" / "TheMovieDB.com").
    upsert_many(
        &db.handle,
        &[
            sample_row(&entity, "IMDB", "tt0903747"),
            sample_row(&entity, "TheMovieDB.com", "1399"),
        ],
    )
    .await
    .expect("upsert with uppercase sources");

    // TMDb-style lookup: lowercase "imdb" must resolve the TVDb-emitted row.
    let ids = find_entity_ids_by_key(&db.pool, ProviderIdEntity::Show, "imdb", "tt0903747")
        .await
        .expect("resolve imdb");
    assert_eq!(
        ids,
        vec![entity.clone()],
        "IMDB-seeded row must resolve via 'imdb'"
    );

    // Reverse direction: seed lowercase, resolve with the uppercase label.
    let entity2 = ProviderIdRowId::new().to_string();
    upsert_many(&db.handle, &[sample_row(&entity2, "imdb", "tt6666666")])
        .await
        .expect("upsert lowercase");
    let ids = find_entity_ids_by_key(&db.pool, ProviderIdEntity::Show, "IMDB", "tt6666666")
        .await
        .expect("resolve IMDB");
    assert_eq!(
        ids,
        vec![entity2],
        "imdb-seeded row must resolve via 'IMDB'"
    );

    // The batched OR-chain builder lowercases candidates too.
    let candidates = vec![("IMDB".to_owned(), "tt0903747".to_owned())];
    let ids = find_entity_ids_by_keys(&db.pool, ProviderIdEntity::Show, &candidates)
        .await
        .expect("resolve by candidates");
    assert!(
        ids.contains(&entity),
        "OR-chain resolution must be case-insensitive too"
    );
}

/// Issue 8 regression: the multi-candidate lookup must use a row-value IN.
/// The old per-candidate OR chain built a left-deep expression tree that both
/// defeated the `idx_provider_ids_key` index and exceeded SQLite's 1000-depth
/// limit for the WriteActor's id-first reconcile (500-700 cast/crew/genre/
/// company ids for a big movie in ONE query) — aborting enrichment. 450
/// candidates must resolve without error and return exactly the matches.
#[tokio::test]
async fn multi_candidate_lookup_handles_450_pairs_without_expression_tree_error() {
    let db = test_support::test_db().await;
    let entity_a = ProviderIdRowId::new().to_string();
    let entity_b = ProviderIdRowId::new().to_string();

    // Seed a few matching rows first, then query with 450 candidates.
    upsert_many(
        &db.handle,
        &[
            sample_row(&entity_a, "imdb", "tt0903747"),
            sample_row(&entity_b, "tmdb", "tmdb-tv-1396"),
        ],
    )
    .await
    .expect("upsert");

    let mut candidates: Vec<(String, String)> = (0..448)
        .map(|i| (format!("provider-{i}"), format!("key-{i}")))
        .collect();
    // Two of the 450 must match; the rest are noise. The uppercase source
    // name also exercises the insert-side lowercase normalization.
    candidates.push(("IMDB".to_owned(), "tt0903747".to_owned()));
    candidates.push(("tmdb".to_owned(), "tmdb-tv-1396".to_owned()));
    assert_eq!(candidates.len(), 450);

    let ids = find_entity_ids_by_keys(&db.pool, ProviderIdEntity::Show, &candidates)
        .await
        .expect("450-candidate pool lookup must not hit the expression-tree limit");
    assert_eq!(
        ids.len(),
        2,
        "only the two matching candidates resolve: {ids:?}"
    );
    assert!(ids.contains(&entity_a));
    assert!(ids.contains(&entity_b));

    // The WriteActor's connection-based batched variant shares the same
    // builder and must behave identically.
    let mut conn = db.pool.acquire().await.expect("acquire connection");
    let map = find_entity_ids_with_keys_on(&mut conn, ProviderIdEntity::Show, &candidates)
        .await
        .expect("450-candidate conn lookup must not hit the expression-tree limit");
    assert_eq!(
        map.len(),
        2,
        "only the two matching candidates resolve: {map:?}"
    );
    assert_eq!(
        map.get(&("imdb".to_owned(), "tt0903747".to_owned())),
        Some(&entity_a)
    );
    assert_eq!(
        map.get(&("tmdb".to_owned(), "tmdb-tv-1396".to_owned())),
        Some(&entity_b)
    );
}

#[tokio::test]
async fn delete_for_entity_clears_all_rows_for_the_entity() {
    let db = test_support::test_db().await;
    let entity = ProviderIdRowId::new().to_string();

    upsert_many(
        &db.handle,
        &[
            sample_row(&entity, "tvdb", "tvdb-tv-1396"),
            sample_row(&entity, "imdb", "tt0903747"),
        ],
    )
    .await
    .expect("upsert");

    delete_for_entity(&db.handle, ProviderIdEntity::Show, &entity)
        .await
        .expect("delete");

    let rows = find_ids_for_entity(&db.pool, ProviderIdEntity::Show, &entity)
        .await
        .expect("find");
    assert!(
        rows.is_empty(),
        "polymorphic-FK cleanup must remove all rows"
    );
}

#[tokio::test]
async fn delete_for_entity_does_not_touch_other_entities() {
    let db = test_support::test_db().await;
    let show = ProviderIdRowId::new().to_string();
    let person = ProviderIdRowId::new().to_string();

    upsert_many(
        &db.handle,
        &[
            sample_row(&show, "tvdb", "tvdb-tv-1396"),
            NewProviderId {
                entity_type: ProviderIdEntity::Person,
                entity_id: person.clone(),
                provider: "tmdb".to_owned(),
                provider_key: "tmdb-person-123".to_owned(),
            },
        ],
    )
    .await
    .expect("upsert");

    delete_for_entity(&db.handle, ProviderIdEntity::Show, &show)
        .await
        .expect("delete show");

    let person_rows = find_ids_for_entity(&db.pool, ProviderIdEntity::Person, &person)
        .await
        .expect("find");
    assert_eq!(person_rows.len(), 1, "other entity's rows must survive");
}
