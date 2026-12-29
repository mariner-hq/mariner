use super::*;
mod tvmaze;
use mariner_providers::{ProviderEpisode, ProviderGenre, ProviderImage, ProviderTranslation};

#[derive(Default)]
struct DelayedScan {
    fetching: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl MatchProvider for DelayedScan {
    fn name(&self) -> &'static str {
        "stub"
    }

    async fn search(
        &self,
        _: &str,
        _: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        unreachable!("stored matches must not be resolved by title")
    }

    async fn fetch_details(&self, id: &str) -> Result<ProviderMetadata, ProviderError> {
        if id == "uk" {
            self.fetching.notify_one();
            self.release.notified().await;
        }
        Ok(office(id, &[1]))
    }
}

#[tokio::test]
async fn direct_and_bulk_apply_observe_the_writer_admission_boundary() {
    for bulk in [false, true] {
        exercise_admission(bulk, true).await;
        exercise_admission(bulk, false).await;
    }
}

async fn exercise_admission(bulk: bool, saturated: bool) {
    let db = test_support::test_db().await;
    let dir = TempDir::new().unwrap();
    let (_, item) =
        setup_library_with_item(&db.handle, LibraryType::Movie, &dir, "Office.mkv").await;
    // Keep a second actor unstarted until its command is admitted and the
    // bulk deadline expires. No scheduling assumptions about SQLite or the OS.
    let (writer, handle) = mariner_db::write_actor::WriteActor::new(&db.db_path())
        .await
        .unwrap();
    let svc = EnrichmentService::new(
        db.pool.clone(),
        Gateway::new().with_match_providers(LibraryType::Movie, vec![stub_provider()]),
        EventBus::new(),
        handle.clone(),
    )
    .with_per_item_timeout(if saturated { 1 } else { 5 });
    let config = EnrichmentJobConfig {
        mode: EnrichmentMode::Apply,
        targets: vec![EnrichmentJobTarget {
            kind: EnrichmentTargetKind::Item,
            id: item.id.to_string(),
            provider: Some("stub".into()),
            provider_id: Some("stub-movie-full".into()),
        }],
        filter: None,
        dry_run: false,
    };
    let job = async {
        if bulk {
            svc.run_bulk_job(bulk_job_context(&config))
                .await
                .map(|outcome| {
                    assert_eq!(
                        outcome.summary.as_deref(),
                        Some("1/1 targets enriched, 0 failed")
                    );
                })
                .map_err(|e| e.to_string())
        } else {
            svc.apply_provider_metadata(item.id.clone(), "stub", "stub-movie-full")
                .await
                .map_err(|e| e.to_string())
        }
    };
    tokio::pin!(job);
    if saturated {
        let held = handle.reserve_low_lane().await;
        let error = job.await.unwrap_err();
        assert!(error.contains("timed out"), "{error}");
        drop(held);
        assert_eq!(handle.queued_low_writes(), 0);
        let worker = writer.spawn();
        handle.shutdown();
        worker.await.unwrap();
        assert!(
            media_metadata::find_optional_by_media_item_id(&db.pool, item.id.clone())
                .await
                .unwrap()
                .is_none()
        );
        return;
    }
    tokio::select! {
        result = &mut job => panic!("job finished before admission: {result:?}"),
        () = async { while handle.queued_low_writes() == 0 { tokio::task::yield_now().await; } } => {}
    }
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(6)).await;
    assert!(futures_util::poll!(&mut job).is_pending());
    tokio::time::resume();
    assert!(
        media_metadata::find_optional_by_media_item_id(&db.pool, item.id.clone())
            .await
            .unwrap()
            .is_none()
    );
    let worker = writer.spawn();
    job.await.unwrap();
    assert_eq!(
        media_metadata::find_by_media_item_id(&db.pool, item.id.clone())
            .await
            .unwrap()
            .provider_id
            .as_deref(),
        Some("stub-movie-full")
    );
    handle.shutdown();
    worker.await.unwrap();
}

#[tokio::test]
async fn series_only_lead_keeps_billing_across_matched_episodes_and_refresh() {
    let db = test_support::test_db().await;
    let h = &db.handle;
    let lib = test_support::seed_library(h, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(h, &lib.id, "The Office", None).await;
    let season = test_support::seed_tv_season(h, &show.id, 1).await;
    for n in 1..=2 {
        insert_episode_item(
            h,
            &lib.id,
            &season.id,
            n,
            &format!("/tv/office S01E0{n}.mkv"),
        )
        .await;
    }
    let mut previous = None;
    for refresh in [false, true] {
        let mut metadata = office("uk", &[1, 2]);
        metadata.cast = ["Zed Lead", "Amy Supporting"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| ProviderCastMember {
                name: name.into(),
                provider_id: Some(format!("actor-{i}")),
                order: Some(i as i64),
                character: None,
                image_url: None,
                remote_ids: vec![],
                translations: vec![],
            })
            .collect();
        h.enrich_show_full(show.id.clone(), lib.id.clone(), metadata, refresh)
            .await
            .unwrap();
        let cast = models::person::find_aggregated_cast_for_show(&db.pool, show.id.clone())
            .await
            .unwrap();
        let season_cast =
            models::person::find_aggregated_cast_for_season(&db.pool, season.id.clone())
                .await
                .unwrap();
        assert_eq!(cast.len(), 2);
        assert_eq!(cast[0].name, "Zed Lead");
        assert_eq!(cast[0].appearances, 2);
        assert_eq!(season_cast[0].person_id, cast[0].person_id);
        if let Some(id) = previous.replace(cast[0].person_id.clone()) {
            assert_eq!(cast[0].person_id, id);
        }
    }
}

#[tokio::test]
async fn bulk_apply_fences_a_scan_that_finishes_with_an_older_snapshot() {
    let db = test_support::test_db().await;
    let h = &db.handle;
    let lib = test_support::seed_library(h, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(h, &lib.id, "The Office", None).await;
    let season = test_support::seed_tv_season(h, &show.id, 1).await;
    let ep = insert_episode_item(h, &lib.id, &season.id, 1, "/tv/office S01E01.mkv").await;
    h.enrich_show_full(show.id.clone(), lib.id, office("uk", &[1]), false)
        .await
        .unwrap();
    let provider = Arc::new(DelayedScan::default());
    let svc = EnrichmentService::new(
        db.pool.clone(),
        Gateway::new().with_match_providers(LibraryType::Tv, vec![provider.clone()]),
        EventBus::new(),
        h.clone(),
    );
    let config = EnrichmentJobConfig {
        mode: EnrichmentMode::Apply,
        targets: vec![EnrichmentJobTarget {
            kind: EnrichmentTargetKind::Show,
            id: show.id.to_string(),
            provider: Some("stub".into()),
            provider_id: Some("us".into()),
        }],
        filter: None,
        dry_run: false,
    };
    let scan = svc.enrich_show_full(show.id.clone());
    let apply = async {
        provider.fetching.notified().await;
        svc.run_bulk_job(bulk_job_context(&config)).await.unwrap();
        provider.release.notify_one();
    };
    let (result, ()) =
        tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(scan, apply) })
            .await
            .unwrap();
    assert!(result.is_err());
    assert_eq!(
        media_metadata::find_by_media_item_id(&db.pool, ep)
            .await
            .unwrap()
            .title,
        "us-1"
    );
    assert_eq!(
        tv_show::find_by_id(&db.pool, show.id)
            .await
            .unwrap()
            .provider_id
            .as_deref(),
        Some("us")
    );
}

fn office(key: &str, slots: &[i64]) -> ProviderMetadata {
    let old = key == "uk";
    let translations = if old {
        vec![ProviderTranslation {
            language: "fr".into(),
            field: "title".into(),
            value: "Bureau UK".into(),
        }]
    } else {
        vec![]
    };
    ProviderMetadata {
        provider: "stub".into(),
        provider_id: key.into(),
        title: "The Office".into(),
        media_type: ProviderMediaType::Tv,
        year: Some(if old { 2001 } else { 2005 }),
        overview: old.then(|| "Wernham Hogg".into()),
        images: if old {
            vec![ProviderImage::new("https://example.test/uk.jpg", "poster")]
        } else {
            vec![]
        },
        genres: if old {
            vec![ProviderGenre {
                provider_id: Some("uk-genre".into()),
                name: "Comedy".into(),
                remote_ids: vec![],
                canonical_key: None,
            }]
        } else {
            vec![]
        },
        seasons: vec![ProviderSeason {
            season_number: 1,
            provider_id: Some(format!("{key}-season")),
            poster_url: old.then(|| "https://example.test/season.jpg".into()),
            episodes: slots
                .iter()
                .map(|n| ProviderEpisode {
                    season_number: 1,
                    episode_number: *n,
                    name: Some(format!("{key}-{n}")),
                    provider_id: Some(format!("{key}-ep-{n}")),
                    still_url: old.then(|| "https://example.test/still.jpg".into()),
                    vote_average: old.then_some(8.0),
                    vote_count: old.then_some(250),
                    translations: translations.clone(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }],
        translations,
        ..Default::default()
    }
}

#[tokio::test]
async fn scan_links_a_user_title_once_and_skips_conflicting_and_nfo_episodes() {
    use mariner_db::models::provider_id::{ProviderIdEntity, find_ids_for_entity};

    let db = test_support::test_db().await;
    let (h, p) = (&db.handle, &db.pool);
    let lib = test_support::seed_library(h, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(h, &lib.id, "The Office", None).await;
    let season = test_support::seed_tv_season(h, &show.id, 1).await;
    let mut items = Vec::new();
    for (number, provider, key) in [
        (1, "user", None),
        (2, "stub", Some("different-episode")),
        (3, "nfo", None),
    ] {
        let id =
            insert_episode_item(h, &lib.id, &season.id, number, &format!("/tv/{number}.mkv")).await;
        test_support::seed_media_metadata_with(
            h,
            &id,
            "Local title",
            test_support::SeedMediaMetadata {
                provider: Some(provider.into()),
                provider_id: key.map(str::to_owned),
                ..Default::default()
            },
        )
        .await;
        items.push(id);
    }

    // The second snapshot has different ids, stills, translations and genres.
    for key in ["us", "uk"] {
        let result = h
            .enrich_show_full(
                show.id.clone(),
                lib.id.clone(),
                office(key, &[1, 2, 3]),
                false,
            )
            .await
            .unwrap();
        assert_eq!(result.episodes_written, 0);
    }
    for (index, id) in items.iter().enumerate() {
        let row = media_metadata::find_by_media_item_id(p, id.clone())
            .await
            .unwrap();
        assert_eq!(row.title, "Local title");
        let ids = find_ids_for_entity(p, ProviderIdEntity::Episode, id.as_str())
            .await
            .unwrap();
        if index == 0 {
            assert_eq!(ids.len(), 1);
            assert_eq!(ids[0].provider_key, "us-ep-1");
        } else {
            assert!(ids.is_empty());
        }
        assert!(
            genre::find_genres_for_item(p, id.clone())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            models::media_image::find_by_item_id(p, id.clone())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            models::metadata_translation::find_for_entity(p, "episode", id.as_str())
                .await
                .unwrap()
                .is_empty()
        );
    }
}

#[tokio::test]
async fn office_uk_to_us_replaces_verified_and_unmatched_slots_without_losing_local_data() {
    let db = test_support::test_db().await;
    let (h, p) = (&db.handle, &db.pool);
    let lib = test_support::seed_library(h, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(h, &lib.id, "The Office", None).await;
    let season = test_support::seed_tv_season(h, &show.id, 1).await;
    let mut ids = Vec::new();
    for n in 1..=4 {
        ids.push(
            insert_episode_item(
                h,
                &lib.id,
                &season.id,
                n,
                &format!("/tv/The Office S01E0{n}.mkv"),
            )
            .await,
        );
    }
    test_support::seed_media_metadata_with(
        h,
        &ids[3],
        "Local",
        test_support::SeedMediaMetadata {
            provider: Some("nfo".into()),
            needs_review: true,
            ..Default::default()
        },
    )
    .await;
    let mut partial = office("partial", &[1]);
    partial.seasons[0].episode_count = Some(2);
    let stub = StubProvider::with_custom_data(vec![
        office("uk", &[1, 3, 4]),
        office("us", &[1, 2, 4]),
        partial,
    ]);
    let svc = EnrichmentService::new(
        p.clone(),
        Gateway::new().with_match_providers(LibraryType::Tv, vec![Arc::new(stub)]),
        EventBus::new(),
        h.clone(),
    );
    svc.apply_provider_metadata_for_show(show.id.clone(), "stub", "uk")
        .await
        .unwrap();
    let before = media_metadata::find_by_media_item_id(p, ids[0].clone())
        .await
        .unwrap();
    let file = media_item::find_by_id(p, ids[0].clone()).await.unwrap();
    assert_eq!(before.title, "uk-1");
    assert!(
        !models::media_image::find_by_item_id(p, ids[0].clone())
            .await
            .unwrap()
            .is_empty()
    );
    test_support::seed_metadata_override(h, &ids[0], "title", "Personal title").await;
    let user = test_support::seed_user(h, "viewer", false).await;
    test_support::seed_user_favorite(h, p, &user.id, &ids[0]).await;
    let history = test_support::seed_playback_state(h, p, &user.id, &ids[0], 42., 100.).await;
    for key in ["missing", "partial"] {
        assert!(
            svc.apply_provider_metadata_for_show(show.id.clone(), "stub", key)
                .await
                .is_err()
        );
        assert_eq!(
            media_metadata::find_by_media_item_id(p, ids[0].clone())
                .await
                .unwrap(),
            before
        );
    }
    let stale = h.match_ticket(show.id.as_str()).await;
    for _ in 0..2 {
        let result = svc
            .apply_provider_metadata_for_show(show.id.clone(), "stub", "us")
            .await
            .unwrap();
        assert_eq!(result.episodes_written, 2);
    }
    assert!(stale.commit().await.is_err());
    // Auto on a UK-only slot must consult the US parent, never filename search.
    let auto = EnrichmentJobConfig {
        mode: EnrichmentMode::Auto,
        targets: vec![EnrichmentJobTarget {
            kind: EnrichmentTargetKind::Item,
            id: ids[2].to_string(),
            provider: None,
            provider_id: None,
        }],
        filter: None,
        dry_run: false,
    };
    svc.run_bulk_job(bulk_job_context(&auto)).await.unwrap();
    svc.enrich_show_full(show.id.clone()).await.unwrap();
    let root = tv_show::find_by_id(p, show.id.clone()).await.unwrap();
    assert_eq!(root.year, Some(2005));
    assert!(root.overview.is_none());
    assert!(
        models::media_image::find_by_show_id(p, show.id.clone())
            .await
            .unwrap()
            .is_empty()
    );
    let season = tv_season::find_by_id(p, season.id).await.unwrap();
    assert_eq!(season.provider_id.as_deref(), Some("us-season"));
    assert!(season.poster_url.is_none());
    for (id, title) in ids
        .iter()
        .zip(["us-1", "us-2", "The Office S01E03", "Local"])
    {
        let row = media_metadata::find_by_media_item_id(p, id.clone())
            .await
            .unwrap();
        assert_eq!(row.title, title);
        if id == &ids[2] {
            assert!(row.needs_review);
            assert!(row.provider_id.is_none());
        }
        assert!(row.mariner_score.is_none());
        assert!(
            models::media_image::find_by_item_id(p, id.clone())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            genre::find_genres_for_item(p, id.clone())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            models::metadata_translation::find_for_entity(p, "episode", id.as_str())
                .await
                .unwrap()
                .is_empty()
        );
    }
    let after = media_metadata::find_by_media_item_id(p, ids[0].clone())
        .await
        .unwrap();
    assert_eq!(after.id, before.id);
    assert_eq!(after.provider_id.as_deref(), Some("us-ep-1"));
    assert_eq!(
        media_item::find_by_id(p, ids[0].clone()).await.unwrap(),
        file
    );
    assert_eq!(
        models::metadata_override::find_by_media_item_id_and_field(p, ids[0].clone(), "title")
            .await
            .unwrap()
            .override_value,
        "Personal title"
    );
    assert!(
        models::favorite::is_favorited(p, user.id.clone(), ids[0].clone())
            .await
            .unwrap()
    );
    assert_eq!(
        models::playback_state::find_by_user_and_item(p, user.id, ids[0].clone())
            .await
            .unwrap()
            .unwrap()
            .id,
        history.id
    );
    assert!(
        svc.apply_provider_metadata(ids[3].clone(), "stub", "us")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn dotted_siblings_and_legacy_sidecars_never_share_ownership() {
    let db = test_support::test_db().await;
    let (h, p) = (&db.handle, &db.pool);
    let dir = TempDir::new().unwrap();
    let lib = test_support::seed_library(h, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(h, &lib.id, "The Office", None).await;
    let season = test_support::seed_tv_season(h, &show.id, 1).await;
    let one = dir.path().join("Office.S01E01.mkv");
    let two = dir.path().join("Office.S01E02.mkv");
    let legacy = dir.path().join("Office.nfo");
    std::fs::write(&one, b"x").unwrap();
    std::fs::write(&legacy, b"legacy").unwrap();
    assert_eq!(
        service::sidecar(one.to_str().unwrap()).await.unwrap(),
        Some(legacy)
    );
    std::fs::write(&two, b"x").unwrap();
    std::fs::write(one.with_extension("nfo"), b"local").unwrap();
    let first = insert_episode_item(h, &lib.id, &season.id, 1, one.to_str().unwrap()).await;
    let second = insert_episode_item(h, &lib.id, &season.id, 2, two.to_str().unwrap()).await;
    test_support::seed_media_metadata(h, &first, "Local").await;
    let svc = EnrichmentService::new(
        p.clone(),
        Gateway::new().with_match_providers(
            LibraryType::Tv,
            vec![Arc::new(StubProvider::with_custom_data(vec![office(
                "us",
                &[1, 2],
            )]))],
        ),
        EventBus::new(),
        h.clone(),
    );
    svc.apply_provider_metadata_for_show(show.id.clone(), "stub", "us")
        .await
        .unwrap();
    svc.enrich_show_full(show.id).await.unwrap();
    assert!(
        svc.apply_provider_metadata(first.clone(), "stub", "us")
            .await
            .unwrap_err()
            .to_string()
            .contains("NFO")
    );
    assert_eq!(
        media_metadata::find_by_media_item_id(p, first)
            .await
            .unwrap()
            .title,
        "Local"
    );
    assert_eq!(
        media_metadata::find_by_media_item_id(p, second)
            .await
            .unwrap()
            .title,
        "us-2"
    );
}

#[tokio::test]
async fn ambiguous_unlinked_episode_apply_never_attaches_a_different_slot() {
    let db = test_support::test_db().await;
    let dir = TempDir::new().unwrap();
    let (_, item) =
        setup_library_with_item(&db.handle, LibraryType::Tv, &dir, "Office.S01E01E02.mkv").await;
    let svc = enrichment_service(db.pool.clone(), db.handle.clone()).await;
    let err = svc
        .apply_provider_metadata(item.id.clone(), "stub", "stub-tv-full")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("single episode"), "{err}");
    assert_eq!(
        media_item::find_by_id(&db.pool, item.id.clone())
            .await
            .unwrap(),
        item
    );
    assert!(
        media_metadata::find_optional_by_media_item_id(&db.pool, item.id)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn unlinked_episode_apply_rejects_a_conflicting_stored_number() {
    let db = test_support::test_db().await;
    let (h, p) = (&db.handle, &db.pool);
    let lib = test_support::seed_library(h, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(h, &lib.id, "Full Test Show", None).await;
    let svc = enrichment_service(p.clone(), h.clone()).await;
    svc.apply_provider_metadata_for_show(show.id, "stub", "stub-tv-full")
        .await
        .unwrap();
    let item = test_support::seed_media_item_with(
        h,
        &lib.id,
        "/tv/Full Test Show.S01E01.mkv",
        test_support::SeedMediaItemOptions {
            episode_number: Some(2),
            ..Default::default()
        },
    )
    .await;
    let before = test_support::seed_media_metadata(h, &item.id, "Old episode").await;
    let err = svc
        .apply_provider_metadata(item.id.clone(), "stub", "stub-tv-full")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("stored episode number"), "{err}");
    assert_eq!(
        media_item::find_by_id(p, item.id.clone()).await.unwrap(),
        item
    );
    assert_eq!(
        media_metadata::find_by_media_item_id(p, item.id)
            .await
            .unwrap(),
        before
    );
}

async fn episode_keys(pool: &SqlitePool, id: &ItemId) -> Vec<(String, String, String)> {
    use models::provider_id::{ProviderIdEntity, find_ids_for_entity};
    find_ids_for_entity(pool, ProviderIdEntity::Episode, id.as_str())
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.id, r.provider, r.provider_key))
        .collect()
}

#[tokio::test]
async fn repeated_episode_identity_across_seasons_cannot_replace_populated_rows() {
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
    let server = MockServer::start().await;
    let one = json!({"id":7,"seasonNumber":1,"number":1,"name":"First"});
    let two = json!({"id":7,"seasonNumber":2,"number":1,"name":"Second"});
    for (endpoint, data) in [
        (
            "/series/42/extended",
            json!({
                "id":42,"name":"Conflicting","translations":{},
                "seasons":[{"id":11,"number":1},{"id":12,"number":2}],
                "episodes":[one,two]
            }),
        ),
        ("/seasons/11/extended", json!({"id":11,"episodes":[one]})),
        ("/seasons/12/extended", json!({"id":12,"episodes":[two]})),
        ("/artwork/types", json!([])),
        ("/series/42/artworks", json!([])),
    ] {
        Mock::given(path(endpoint))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data":data})))
            .mount(&server)
            .await;
    }
    for lang in ["eng", "ara", "deu", "spa", "fra", "por"] {
        Mock::given(path(format!("/series/42/episodes/default/{lang}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data":{"episodes":[{"id":7,"name":"Localized"}]}
            })))
            .mount(&server)
            .await;
    }
    let db = test_support::test_db().await;
    let (h, p) = (&db.handle, &db.pool);
    let lib = test_support::seed_library(h, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(h, &lib.id, "Original", None).await;
    let mut ids = Vec::new();
    for n in [1, 2] {
        let season = test_support::seed_tv_season(h, &show.id, n).await;
        ids.push(
            insert_episode_item(
                h,
                &lib.id,
                &season.id,
                1,
                &format!("/tv/Original.S0{n}E01.mkv"),
            )
            .await,
        );
    }
    let svc = EnrichmentService::new(
        p.clone(),
        Gateway::new().with_match_providers(
            LibraryType::Tv,
            vec![
                stub_provider(),
                Arc::new(mariner_providers::TvdbProvider::for_test_server(
                    server.uri(),
                )),
            ],
        ),
        EventBus::new(),
        h.clone(),
    );
    svc.apply_provider_metadata_for_show(show.id.clone(), "stub", "stub-tv-full")
        .await
        .unwrap();
    let snapshot = || async {
        let mut rows = Vec::new();
        for id in &ids {
            rows.push((
                media_metadata::find_by_media_item_id(p, id.clone())
                    .await
                    .unwrap(),
                episode_keys(p, id).await,
            ));
        }
        rows
    };
    let before = snapshot().await;
    assert!(before.iter().all(|(_, keys)| !keys.is_empty()));
    let generation = h.match_ticket(show.id.as_str()).await;
    let result = svc
        .apply_provider_metadata_for_show(show.id.clone(), "tvdb", "42")
        .await;
    let after = snapshot().await;
    assert!(
        result.is_err(),
        "duplicate accepted: {result:?}, keys: {:?}",
        after
            .iter()
            .map(|(row, keys)| (&row.provider_id, keys.len()))
            .collect::<Vec<_>>()
    );
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("conflicting provider inventory")
    );
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        requests.len(),
        1,
        "reject duplicate keys before joining translations"
    );
    assert_eq!(requests[0].url.path(), "/series/42/extended");
    assert_eq!(before, after);
    assert!(generation.commit().await.is_ok());
}

#[tokio::test]
async fn music_apply_relinks_without_renumbering_a_renamed_track() {
    let db = test_support::test_db().await;
    let (h, p) = (&db.handle, &db.pool);
    let lib = test_support::seed_library(h, "Music", LibraryType::Music, "").await;
    let old = test_support::seed_album(h, "Original Album").await;
    let user = test_support::seed_user(h, "listener", false).await;
    let record = ProviderMetadata {
        provider: "stub".into(),
        provider_id: "release".into(),
        media_type: ProviderMediaType::Music,
        title: "New Album".into(),
        ..Default::default()
    };
    let svc = EnrichmentService::new(
        p.clone(),
        Gateway::new().with_match_providers(
            LibraryType::Music,
            vec![Arc::new(StubProvider::with_custom_data(vec![record]))],
        ),
        EventBus::new(),
        h.clone(),
    );
    // A scanner relink can change the path without changing the file's
    // existing track number. Only a missing coordinate needs the filename.
    for (name, stored, expected) in [
        ("01 Song.flac", Some(7), 7),
        ("02 Other.flac", None, 2),
        ("Unnumbered.flac", Some(9), 9),
    ] {
        let item = test_support::seed_media_item_with(
            h,
            &lib.id,
            &format!("/music/Artist/New Album/{name}"),
            test_support::SeedMediaItemOptions {
                album_id: Some(old.id.clone()),
                track_number: stored,
                ..Default::default()
            },
        )
        .await;
        let playback = test_support::seed_playback_state(h, p, &user.id, &item.id, 42., 100.).await;
        svc.apply_provider_metadata(item.id.clone(), "stub", "release")
            .await
            .unwrap();
        let after = media_item::find_by_id(p, item.id.clone()).await.unwrap();
        assert_eq!(after.id, item.id);
        assert_eq!(after.path, item.path);
        let album = after.album_id.expect("Apply linked the new album");
        assert_ne!(album, old.id);
        assert_eq!(
            models::album::find_by_id(p, album).await.unwrap().title,
            mariner_types::normalize_name("New Album")
        );
        assert_eq!(
            models::album::find_by_id(p, old.id.clone()).await.unwrap(),
            old
        );
        assert_eq!(
            models::playback_state::find_by_user_and_item(p, user.id.clone(), item.id)
                .await
                .unwrap(),
            Some(playback)
        );
        assert_eq!(after.track_number, Some(expected), "{name}");
    }
}

#[tokio::test]
async fn invalid_music_details_leave_existing_album_and_metadata_intact() {
    use mariner_providers::{
        ItunesProvider, MusicBrainzProvider, ProviderPacerRegistry,
        http_client::build_test_http_client,
    };
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;
    let album = test_support::seed_album(&db.handle, "Original Album").await;
    let item = test_support::seed_media_item_with(
        &db.handle,
        &lib.id,
        "/music/01 Track.mp3",
        test_support::SeedMediaItemOptions {
            album_id: Some(album.id),
            track_number: Some(1),
            ..Default::default()
        },
    )
    .await;
    test_support::seed_media_metadata(&db.handle, &item.id, "Original").await;
    test_support::seed_metadata_override(&db.handle, &item.id, "title", "Personal title").await;
    let before = media_metadata::find_by_media_item_id(&db.pool, item.id.clone())
        .await
        .unwrap();
    for (name, key, endpoint, body) in [
        (
            "itunes",
            "itunes-music-42",
            "/lookup",
            json!({"results":[{"collectionId":43,"collectionName":"Wrong"}]}),
        ),
        (
            "itunes",
            "itunes-music-42",
            "/lookup",
            json!({"results":[{"collectionId":42}]}),
        ),
        (
            "musicbrainz",
            "mb-music-abc",
            "/release-group/abc",
            json!({"id":"xyz","title":"Wrong"}),
        ),
        (
            "musicbrainz",
            "mb-music-abc",
            "/release-group/abc",
            json!({"id":"abc","title":"  ","artist-credit":[{"name":"Artist"}]}),
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(path(endpoint))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&server)
            .await;
        let provider: Arc<dyn MatchProvider> = if name == "itunes" {
            Arc::new(ItunesProvider::with_mock_base(
                build_test_http_client(),
                server.uri(),
            ))
        } else {
            Arc::new(MusicBrainzProvider::with_mock_base(
                build_test_http_client(),
                server.uri(),
                &ProviderPacerRegistry::new(),
            ))
        };
        let service = EnrichmentService::new(
            db.pool.clone(),
            Gateway::new().with_match_providers(LibraryType::Music, vec![provider]),
            EventBus::new(),
            db.handle.clone(),
        );
        let error = service
            .apply_provider_metadata(item.id.clone(), name, key)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("mismatched") || error.to_string().contains("title"),
            "{error}"
        );
        assert_eq!(
            models::metadata_override::find_by_media_item_id_and_field(
                &db.pool,
                item.id.clone(),
                "title"
            )
            .await
            .unwrap()
            .override_value,
            "Personal title"
        );
        assert_eq!(
            media_item::find_by_id(&db.pool, item.id.clone())
                .await
                .unwrap(),
            item
        );
        assert_eq!(
            media_metadata::find_by_media_item_id(&db.pool, item.id.clone())
                .await
                .unwrap(),
            before
        );
    }
}

#[tokio::test]
#[ignore = "local timing fixture with 5000 files; run explicitly with --ignored --nocapture"]
async fn dense_replacement_inspection_and_checkpoint_latency() {
    use mariner_db::write_actor::{SqlValue, TableName};
    use std::time::Instant;
    let db = test_support::test_db().await;
    let h = &db.handle;
    let dir = TempDir::new().unwrap();
    let lib = test_support::seed_library(h, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(h, &lib.id, "The Office", None).await;
    let season = test_support::seed_tv_season(h, &show.id, 1).await;
    let mut ids = Vec::new();
    let slots: Vec<_> = (1..=5000).collect();
    for &n in &slots {
        let file = dir.path().join(format!("Office.S01E{n:04}.mkv"));
        std::fs::write(&file, b"x").unwrap();
        if n % 100 == 0 {
            std::fs::write(file.with_extension("nfo"), b"local").unwrap();
        }
        ids.push(insert_episode_item(h, &lib.id, &season.id, n, file.to_str().unwrap()).await);
    }
    let user = test_support::seed_user(h, "viewer", false).await;
    let state = test_support::seed_playback_state(h, &db.pool, &user.id, &ids[0], 1., 100.).await;
    let mut metadata = office("uk", &slots);
    metadata.cast = (1..=15)
        .map(|n| ProviderCastMember {
            name: format!("Actor {n}"),
            provider_id: Some(format!("actor-{n}")),
            character: Some(format!("Role {n}")),
            image_url: None,
            order: Some(n),
            remote_ids: vec![],
            translations: vec![],
        })
        .collect();
    let svc = EnrichmentService::new(db.pool.clone(), Gateway::new(), EventBus::new(), h.clone());
    let started = Instant::now();
    let checked = svc.checked_episodes(&show.id).await.unwrap();
    let inspection = started.elapsed();
    assert_eq!(checked.values().filter(|file| file.protected).count(), 50);
    // Hold selection at BEGIN until the high lane is populated.
    let lock = db.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let (reply, result) = oneshot::channel();
    h.send_low(WriteCommand::ReplaceShowMatch {
        lease: h
            .match_ticket(show.id.as_str())
            .await
            .commit()
            .await
            .unwrap(),
        show_id: show.id,
        library_id: lib.id,
        checked,
        metadata,
        reply,
    })
    .await
    .unwrap();
    while h.queued_low_writes() != 0 {
        tokio::task::yield_now().await;
    }
    let mut checkpoints = Vec::new();
    for n in 2..=9 {
        let (reply, rx) = oneshot::channel();
        h.send_high(WriteCommand::GenericUpdate {
            table: TableName::PlaybackState,
            set_columns: vec!["position_seconds"],
            set_values: vec![SqlValue::real(f64::from(n))],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(state.id.as_str())],
            reply,
        })
        .await
        .unwrap();
        checkpoints.push(rx);
    }
    let start = Instant::now();
    lock.rollback().await.unwrap();
    let result = result.await.unwrap().unwrap();
    let commit = start.elapsed();
    assert_eq!(result.episodes_written, 4950);
    assert_eq!(result.remaining.incomplete_episodes, 50);
    assert_eq!(result.remaining.incomplete_episode_paths.len(), 20);
    let mut elapsed = Vec::new();
    for rx in checkpoints {
        assert_eq!(rx.await.unwrap().unwrap(), 1);
        elapsed.push(start.elapsed());
    }
    eprintln!("Dense: inspection {inspection:?}, commit {commit:?}, high checkpoints {elapsed:?}");
}

#[tokio::test]
async fn tvdb_artwork_503_preserves_an_existing_movie_and_its_artwork() {
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
    let server = MockServer::start().await;
    for (endpoint, response) in [
        (
            "/movies/42/extended",
            ResponseTemplate::new(200)
                .set_body_json(json!({"data":{"id":42,"name":"Other movie"},"status":"success"})),
        ),
        (
            "/artwork/types",
            ResponseTemplate::new(200).set_body_json(json!({"data":[],"status":"success"})),
        ),
        ("/movies/42/artworks", ResponseTemplate::new(503)),
    ] {
        Mock::given(path(endpoint))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
    }
    let db = test_support::test_db().await;
    let dir = TempDir::new().unwrap();
    let (_, item) =
        setup_library_with_item(&db.handle, LibraryType::Movie, &dir, "Example Title.mkv").await;
    let mut old = office("uk", &[]);
    old.media_type = ProviderMediaType::Movie;
    old.seasons.clear();
    let service = EnrichmentService::new(
        db.pool.clone(),
        Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![
                Arc::new(StubProvider::with_custom_data(vec![old])),
                Arc::new(mariner_providers::TvdbProvider::for_test_server(
                    server.uri(),
                )),
            ],
        ),
        EventBus::new(),
        db.handle.clone(),
    );
    service
        .apply_provider_metadata(item.id.clone(), "stub", "uk")
        .await
        .unwrap();
    let before = media_metadata::find_by_media_item_id(&db.pool, item.id.clone())
        .await
        .unwrap();
    let images = models::media_image::find_by_item_id(&db.pool, item.id.clone())
        .await
        .unwrap();
    assert!(!images.is_empty());
    assert!(
        service
            .apply_provider_metadata(item.id.clone(), "tvdb", "42")
            .await
            .is_err()
    );
    assert_eq!(
        media_metadata::find_by_media_item_id(&db.pool, item.id.clone())
            .await
            .unwrap(),
        before
    );
    assert_eq!(
        models::media_image::find_by_item_id(&db.pool, item.id)
            .await
            .unwrap(),
        images
    );
}

#[tokio::test]
async fn authoritative_same_match_clears_omissions_but_keeps_local_art_and_shared_people() {
    use mariner_db::write_actor::{SqlValue, TableName, WritePriority};
    use mariner_providers::{ProviderRemoteId, ProviderTrailer};
    let db = test_support::test_db().await;
    let (h, p) = (&db.handle, &db.pool);
    let dir = TempDir::new().unwrap();
    let (_, item) = setup_library_with_item(h, LibraryType::Movie, &dir, "Movie.mkv").await;
    let apply = |record: ProviderMetadata| async {
        let service = EnrichmentService::new(
            p.clone(),
            Gateway::new().with_match_providers(
                LibraryType::Movie,
                vec![Arc::new(StubProvider::with_custom_data(vec![record]))],
            ),
            EventBus::new(),
            h.clone(),
        );
        service
            .apply_provider_metadata(item.id.clone(), "stub", "stub-movie-full")
            .await
            .unwrap();
    };
    let mut full = StubProvider::new()
        .fetch_details("stub-movie-full")
        .await
        .unwrap();
    full.remote_ids.push(ProviderRemoteId {
        source: "imdb".into(),
        id: "old-alias".into(),
    });
    full.trailers.push(ProviderTrailer {
        provider_id: Some("old-trailer".into()),
        ..Default::default()
    });
    let pinned = "https://example.test/pinned.jpg";
    let local = "https://example.test/local.jpg";
    full.images = vec![
        ProviderImage::new(pinned, "poster"),
        ProviderImage::new(local, "backdrop"),
        ProviderImage::new("https://example.test/obsolete.jpg", "poster"),
    ];
    apply(full).await;
    test_support::seed_metadata_override(h, &item.id, "poster_url", pinned).await;
    h.update(
        WritePriority::Low,
        TableName::MediaItemImages,
        vec!["provider"],
        vec![SqlValue::text("nfo")],
        vec!["media_item_id", "url"],
        vec![SqlValue::text(item.id.as_str()), SqlValue::text(local)],
    )
    .await
    .unwrap();
    let images = || models::media_image::find_by_item_id(p, item.id.clone());
    let mut protected = images().await.unwrap();
    assert_eq!(protected.len(), 3);
    protected.retain(|image| image.url == pinned || image.url == local);
    let linked = || async {
        sqlx::query_as::<_, (i64, i64, i64, i64, i64)>(
            "SELECT (SELECT COUNT(*) FROM media_item_genres WHERE media_item_id=?1),
                    (SELECT COUNT(*) FROM media_item_cast WHERE media_item_id=?1),
                    (SELECT COUNT(*) FROM media_item_crew WHERE media_item_id=?1),
                    (SELECT COUNT(*) FROM media_item_trailers WHERE media_item_id=?1),
                    (SELECT COUNT(*) FROM provider_scores WHERE entity_type='movie' AND entity_id=?1)",
        )
        .bind(&item.id)
        .fetch_one(p)
        .await
        .unwrap()
    };
    let (genres, cast, crew, trailers, scores) = linked().await;
    assert!(genres > 0 && cast > 0 && crew > 0 && trailers > 0 && scores > 0);
    let people =
        || sqlx::query_scalar::<_, String>("SELECT id FROM people ORDER BY id").fetch_all(p);
    let shared = people().await.unwrap();
    assert!(!shared.is_empty());
    let aliases = || {
        models::provider_id::find_ids_for_entity(
            p,
            models::provider_id::ProviderIdEntity::Movie,
            item.id.as_str(),
        )
    };
    assert!(
        aliases()
            .await
            .unwrap()
            .iter()
            .any(|key| key.provider_key == "old-alias")
    );
    let sparse = || ProviderMetadata {
        provider: "stub".into(),
        provider_id: "stub-movie-full".into(),
        media_type: ProviderMediaType::Movie,
        title: "Corrected".into(),
        ..Default::default()
    };
    // A scheduled partial refresh of the same identity can omit namespaces.
    // Its merge semantics must not bleed into the following explicit Apply.
    let (reply, result) = tokio::sync::oneshot::channel();
    h.send_low(WriteCommand::EnrichItemFull {
        item_id: item.id.clone(),
        library_id: item.library_id.clone(),
        metadata: StubProvider::new()
            .fetch_details("stub-movie-full")
            .await
            .unwrap(),
        library_type: LibraryType::Movie,
        needs_review: false,
        refresh: true,
        reply,
    })
    .await
    .unwrap();
    assert_eq!(result.await.unwrap().unwrap().items_written, 1);
    assert!(
        aliases()
            .await
            .unwrap()
            .iter()
            .any(|key| key.provider_key == "old-alias")
    );
    // Same URLs, different order and dimensions must not adopt local rows.
    let evidence = || models::browse_query::related_movies(p, &item.id, None, None);
    let (partial, _) = evidence().await.unwrap();
    assert!(
        partial
            .aliases
            .get("imdb")
            .is_some_and(|ids| ids.iter().any(|key| key == "old-alias"))
    );
    let mut collision = sparse();
    collision.images = vec![
        ProviderImage::new(local, "backdrop"),
        ProviderImage::new(pinned, "poster"),
    ];
    collision.images[1].width = Some(999);
    apply(collision).await;
    let (corrected, _) = evidence().await.unwrap();
    assert!(corrected.aliases.is_empty());
    assert_eq!(images().await.unwrap(), protected);
    assert_eq!(aliases().await.unwrap().len(), 1);
    assert_eq!(linked().await, (0, 0, 0, 0, 0));
    apply(sparse()).await;
    assert_eq!(images().await.unwrap(), protected);
    assert_eq!(linked().await, (0, 0, 0, 0, 0));
    assert_eq!(people().await.unwrap(), shared);
    let remaining = aliases().await.unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].provider_key, "stub-movie-full");
    let row = media_metadata::find_by_media_item_id(p, item.id.clone())
        .await
        .unwrap();
    assert_eq!(row.title, "Corrected");
    assert!(row.overview.is_none() && row.mariner_score.is_none());
}

#[tokio::test]
async fn replacement_preserves_verified_local_titles_even_for_missing_slots() {
    let db = test_support::test_db().await;
    let (h, p) = (&db.handle, &db.pool);
    let dir = TempDir::new().unwrap();
    let (_, movie) = setup_library_with_item(h, LibraryType::Movie, &dir, "Movie.mkv").await;
    let lib = test_support::seed_library(h, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(h, &lib.id, "The Office", None).await;
    let season = test_support::seed_tv_season(h, &show.id, 1).await;
    let matched = insert_episode_item(h, &lib.id, &season.id, 1, "/tv/The Office S01E01.mkv").await;
    let missing = insert_episode_item(h, &lib.id, &season.id, 2, "/tv/The Office S01E02.mkv").await;
    for id in [&movie.id, &matched, &missing] {
        test_support::seed_media_metadata_with(
            h,
            id,
            "Personal title",
            test_support::SeedMediaMetadata {
                provider: Some("user".into()),
                ..Default::default()
            },
        )
        .await;
    }
    let service = enrichment_service(p.clone(), h.clone()).await;
    service
        .apply_provider_metadata(movie.id.clone(), "stub", "stub-movie-full")
        .await
        .unwrap();
    let tv = EnrichmentService::new(
        p.clone(),
        Gateway::new().with_match_providers(
            LibraryType::Tv,
            vec![Arc::new(StubProvider::with_custom_data(vec![office(
                "us",
                &[1],
            )]))],
        ),
        EventBus::new(),
        h.clone(),
    );
    tv.apply_provider_metadata_for_show(show.id, "stub", "us")
        .await
        .unwrap();
    for id in [movie.id, matched, missing] {
        assert_eq!(
            models::metadata_override::find_by_media_item_id_and_field(p, id, "title")
                .await
                .unwrap()
                .override_value,
            "Personal title"
        );
    }
}

#[tokio::test]
async fn rematch_changes_related_movies_without_resetting_playback_or_local_edits() {
    use crate::services::playback::{PlaybackRevision, ProgressSample, SyncOutcome, SyncRequest};
    use crate::services::{BrowseService, PlaybackService, Viewer};
    use models::playback_state::{snapshot, stats_for_user};

    let db = test_support::test_db().await;
    let (h, p) = (&db.handle, &db.pool);
    let dir = TempDir::new().unwrap();
    let (lib, item) =
        setup_library_with_item(h, LibraryType::Movie, &dir, "Original (2001).mkv").await;
    let other = test_support::seed_media_item(h, &lib.id, "/movies/Sequel.mkv").await;
    let user = test_support::seed_user(h, "viewer", true).await;
    let viewer = Viewer::admin(user.id.clone());
    let movie = |key: &str, franchise: Option<&str>| ProviderMetadata {
        provider: "stub".into(),
        provider_id: key.into(),
        title: key.into(),
        media_type: ProviderMediaType::Movie,
        franchise_id: franchise.map(str::to_owned),
        ..Default::default()
    };
    let mut original = movie("original", Some("series"));
    original
        .remote_ids
        .push(mariner_providers::ProviderRemoteId {
            source: "imdb".into(),
            id: "old-alias".into(),
        });
    let stub = StubProvider::with_custom_data(vec![
        original,
        movie("sequel", Some("series")),
        movie("corrected", None),
    ]);
    let svc = EnrichmentService::new(
        p.clone(),
        Gateway::new().with_match_providers(LibraryType::Movie, vec![Arc::new(stub)]),
        EventBus::new(),
        h.clone(),
    );
    svc.apply_provider_metadata(item.id.clone(), "stub", "original")
        .await
        .unwrap();
    svc.apply_provider_metadata(other.id, "stub", "sequel")
        .await
        .unwrap();
    let browse = BrowseService::new(p.clone());
    let rail = || browse.related_movies(&item.id, &viewer, None);
    assert_eq!(rail().await.unwrap().total, 1);
    test_support::seed_metadata_override(h, &item.id, "title", "Personal title").await;
    test_support::seed_user_favorite(h, p, &user.id, &item.id).await;
    let playback = PlaybackService::new(p.clone()).with_write_actor(h.clone());
    let save =
        |request| playback.reconcile(user.id.clone(), item.id.clone(), true, None, Some(request));
    let progress = |base| {
        SyncRequest::Progress(
            crate::PlaybackMutationId::new(),
            Some(PlaybackRevision::new(base).unwrap()),
            ProgressSample::new(98., 100.).unwrap(),
        )
    };
    assert_eq!(
        save(progress(0)).await.unwrap().outcome,
        SyncOutcome::Applied
    );
    let before = snapshot(p, &user.id, &item.id).await.unwrap();
    svc.apply_provider_metadata(item.id.clone(), "stub", "corrected")
        .await
        .unwrap();
    svc.enrich_item_full(item.id.clone()).await.unwrap();
    let after = snapshot(p, &user.id, &item.id).await.unwrap();
    assert_eq!(before.revision, after.revision);
    assert_eq!(before.receipt, after.receipt);
    assert_eq!(before.state, after.state);
    assert_eq!(rail().await.unwrap().total, 0);
    let keys = models::provider_id::find_ids_for_entity(
        p,
        models::provider_id::ProviderIdEntity::Movie,
        item.id.as_str(),
    )
    .await
    .unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].provider_key, "corrected");
    assert!(
        models::favorite::is_favorited(p, user.id.clone(), item.id.clone())
            .await
            .unwrap()
    );
    assert_eq!(
        models::metadata_override::find_by_media_item_id_and_field(p, item.id.clone(), "title")
            .await
            .unwrap()
            .override_value,
        "Personal title"
    );
    let reset = save(SyncRequest::Reset(
        crate::PlaybackMutationId::new(),
        PlaybackRevision::new(after.revision).unwrap(),
    ))
    .await
    .unwrap();
    assert!(reset.state.is_none());
    assert_eq!(
        stats_for_user(p, user.id.clone())
            .await
            .unwrap()
            .total_plays,
        1
    );
    assert_eq!(
        save(progress(reset.revision))
            .await
            .unwrap()
            .state
            .unwrap()
            .play_count,
        2
    );
}

#[tokio::test]
async fn manual_movie_replacement_survives_filename_rescan_and_protects_sidecars() {
    let db = test_support::test_db().await;
    let dir = TempDir::new().unwrap();
    let (_, item) = setup_library_with_item(
        &db.handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;
    let svc = enrichment_service(db.pool.clone(), db.handle.clone()).await;
    svc.apply_provider_metadata(item.id.clone(), "stub", "stub-movie-full")
        .await
        .unwrap();
    svc.apply_provider_metadata(item.id.clone(), "stub", "stub-movie-matrix")
        .await
        .unwrap();
    svc.enrich_item_full(item.id.clone()).await.unwrap();
    let ids = models::provider_id::find_ids_for_entity(
        &db.pool,
        models::provider_id::ProviderIdEntity::Movie,
        item.id.as_str(),
    )
    .await
    .unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(ids[0].provider_key, "stub-movie-matrix");
    assert!(
        genre::find_genres_for_item(&db.pool, item.id.clone())
            .await
            .unwrap()
            .is_empty()
    );
    std::fs::write(
        mariner_providers::nfo_path_for(Path::new(&item.path)),
        "<movie/>",
    )
    .unwrap();
    let err = svc
        .apply_provider_metadata(item.id, "stub", "stub-movie-full")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("NFO"));
}
