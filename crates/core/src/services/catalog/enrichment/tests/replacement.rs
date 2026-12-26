use super::*;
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
async fn admitted_bulk_apply_waits_for_commit_past_the_preparation_deadline() {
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
    .with_per_item_timeout(5);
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
    let job = svc.run_bulk_job(bulk_job_context(&config));
    tokio::pin!(job);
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
    let outcome = job.await.unwrap();
    assert_eq!(
        outcome.summary.as_deref(),
        Some("1/1 targets enriched, 0 failed")
    );
    assert_eq!(
        media_metadata::find_by_media_item_id(&db.pool, item.id)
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
    for (id, title) in ids.iter().zip(["us-1", "us-2", "", "Local"]) {
        let row = media_metadata::find_by_media_item_id(p, id.clone())
            .await
            .unwrap();
        assert_eq!(row.title, title);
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
