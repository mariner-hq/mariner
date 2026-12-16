use super::*;
use crate::test_support;
use crate::{ItemId, SubtitleId};
use mariner_db::models::library::LibraryType;
use mariner_db::models::media_item::{self, NewMediaItem};
use mariner_db::models::subtitle::{self, SubtitleSource};
use mariner_media::subtitles::{ProbedSubtitleStream, RecordingSubtitleRunner, StubSubtitleRunner};

struct TestContext {
    #[allow(dead_code)]
    _db: test_support::TestDb,
    pool: sqlx::SqlitePool,
    handle: WriteActorHandle,
    cache: tempfile::TempDir,
    t: i64,
}

async fn setup() -> TestContext {
    let db = test_support::test_db().await;
    TestContext {
        pool: db.pool.clone(),
        handle: db.handle.clone(),
        cache: tempfile::tempdir().expect("tempdir"),
        t: test_support::now_secs(),
        _db: db,
    }
}

async fn insert_movie(ctx: &TestContext, suffix: &str) -> ItemId {
    let lib = test_support::seed_library(
        &ctx.handle,
        &format!("SubLib_{suffix}"),
        LibraryType::Movie,
        "",
    )
    .await;

    media_item::insert(
        &ctx.handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path(format!("/movies/{suffix}.mkv"))
            .size(1_000_000)
            .mtime(ctx.t)
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert item")
    .id
}

async fn insert_movie_with_dir(ctx: &TestContext, media_dir: &Path, filename: &str) -> ItemId {
    let path = media_dir.join(filename);
    std::fs::write(&path, b"dummy media").expect("write dummy media file");

    let lib = test_support::seed_library(
        &ctx.handle,
        &format!("SubDirLib_{}", filename),
        LibraryType::Movie,
        "",
    )
    .await;

    media_item::insert(
        &ctx.handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path(path.to_string_lossy().to_string())
            .size(11)
            .mtime(ctx.t)
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert item")
    .id
}

fn service_with(ctx: &TestContext, runner: Arc<dyn SubtitleRunner>) -> SubtitleService {
    SubtitleService::with_runner_and_cache_dir(
        ctx.pool.clone(),
        runner,
        ctx.cache.path().to_path_buf(),
    )
    .with_write_actor(ctx.handle.clone())
    // Deterministic tests: background warming is exercised separately.
    .with_pre_extract(false)
}

#[tokio::test]
async fn list_discovers_embedded_tracks_with_language_and_flags() {
    let ctx = setup().await;
    let runner = RecordingSubtitleRunner::with_embedded(vec![
        ProbedSubtitleStream {
            track_index: 1,
            codec: Some("subrip".to_owned()),
            language: Some("eng".to_owned()),
            forced: false,
            is_default: true,
            ..Default::default()
        },
        ProbedSubtitleStream {
            track_index: 2,
            codec: Some("ass".to_owned()),
            language: Some("fra".to_owned()),
            forced: true,
            is_default: false,
            ..Default::default()
        },
    ]);
    let service = service_with(&ctx, Arc::new(runner.clone()));
    let item_id = insert_movie(&ctx, "embedded").await;

    let rows = service.list(item_id, None, None).await.expect("list");

    assert_eq!(rows.len(), 2, "both embedded streams must be discovered");
    assert_eq!(rows[0].track_index, Some(1));
    assert_eq!(rows[0].language.as_deref(), Some("eng"));
    assert_eq!(rows[0].format, "srt");
    assert_eq!(rows[0].source, SubtitleSource::Embedded);
    assert!(rows[0].is_default);
    assert!(!rows[0].forced);
    assert_eq!(rows[1].track_index, Some(2));
    assert_eq!(rows[1].format, "ass");
    assert_eq!(rows[1].language.as_deref(), Some("fra"));
    assert!(rows[1].forced);
}

#[tokio::test]
async fn list_discovers_sidecars_matching_common_filename_conventions() {
    let ctx = setup().await;
    let media_dir = tempfile::tempdir().expect("tempdir");
    let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "Movie.mkv").await;
    for f in [
        "Movie.srt",
        "Movie.en.srt",
        "Movie.fre.ass",
        "Movie.en.forced.vtt",
        "Movie.vtt",
        "Movie.xyz.srt",
    ] {
        std::fs::write(media_dir.path().join(f), b"cues").expect("write sidecar");
    }
    // A non-matching file must be ignored.
    std::fs::write(media_dir.path().join("Other.en.srt"), b"cues").expect("write other");

    let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
    let rows = service.list(item_id, None, None).await.expect("list");

    assert_eq!(rows.len(), 6, "only matching sidecars are discovered");
    let by_path = |suffix: &str| {
        rows.iter()
            .find(|r| r.file_path.as_deref().unwrap().ends_with(suffix))
            .expect("row exists")
    };

    // Exact stem — no language.
    assert_eq!(by_path("Movie.srt").language, None);
    assert_eq!(by_path("Movie.srt").format, "srt");
    assert_eq!(by_path("Movie.vtt").format, "vtt");
    assert_eq!(by_path("Movie.vtt").source, SubtitleSource::External);
    // Language suffixes.
    assert_eq!(by_path("Movie.en.srt").language.as_deref(), Some("en"));
    assert_eq!(by_path("Movie.fre.ass").language.as_deref(), Some("fre"));
    assert_eq!(by_path("Movie.fre.ass").format, "ass");
    // Forced suffix on a sidecar.
    let forced = by_path("Movie.en.forced.vtt");
    assert_eq!(forced.language.as_deref(), Some("en"));
    assert!(forced.forced);
    // Unrecognized suffix — stored with unknown language, not an error.
    assert_eq!(by_path("Movie.xyz.srt").language, None);
}

#[tokio::test]
async fn list_unrecognized_sidecar_suffix_stores_unknown_language_without_erroring() {
    let ctx = setup().await;
    let media_dir = tempfile::tempdir().expect("tempdir");
    let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "Unknown.mkv").await;
    std::fs::write(media_dir.path().join("Unknown.qxx.srt"), b"cues").expect("write sidecar");

    let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
    let rows = service
        .list(item_id, None, None)
        .await
        .expect("list must not error");

    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].language, None,
        "unknown suffix → unknown language, never guessed"
    );
}

#[tokio::test]
async fn list_is_idempotent_and_does_not_rediscover() {
    let ctx = setup().await;
    let runner = RecordingSubtitleRunner::with_embedded(vec![ProbedSubtitleStream {
        track_index: 1,
        codec: Some("webvtt".to_owned()),
        language: Some("eng".to_owned()),
        forced: false,
        is_default: true,
        ..Default::default()
    }]);
    let service = service_with(&ctx, Arc::new(runner.clone()));
    let item_id = insert_movie(&ctx, "idem").await;

    let first = service
        .list(item_id.clone(), None, None)
        .await
        .expect("first list");
    let second = service
        .list(item_id, None, None)
        .await
        .expect("second list");

    assert_eq!(first.len(), 1);
    assert_eq!(second.len(), 1, "second list must not duplicate rows");
    assert_eq!(second[0].id, first[0].id);
    assert_eq!(
        runner.discover_calls(),
        1,
        "discovery must run exactly once"
    );
}

#[tokio::test]
async fn concurrent_list_calls_run_discovery_once() {
    // Without the per-item discovery lock, N concurrent first requests would all
    // see "no rows" and each spawn ffprobe. The delayed discovery widens the race
    // window so the lock is genuinely contended.
    let ctx = setup().await;
    let runner = RecordingSubtitleRunner::with_delayed_discovery(
        vec![ProbedSubtitleStream {
            track_index: 1,
            codec: Some("subrip".to_owned()),
            language: Some("eng".to_owned()),
            forced: false,
            is_default: true,
            ..Default::default()
        }],
        std::time::Duration::from_millis(100),
    );
    let service = service_with(&ctx, Arc::new(runner.clone()));
    let item_id = insert_movie(&ctx, "concurrent").await;

    let (r1, r2, r3, r4, r5) = tokio::join!(
        service.list(item_id.clone(), None, None),
        service.list(item_id.clone(), None, None),
        service.list(item_id.clone(), None, None),
        service.list(item_id.clone(), None, None),
        service.list(item_id, None, None),
    );
    for result in [r1, r2, r3, r4, r5] {
        assert_eq!(result.expect("list").len(), 1, "all calls return the rows");
    }
    assert_eq!(
        runner.discover_calls(),
        1,
        "concurrent first requests must run discovery exactly once"
    );
}

#[tokio::test]
async fn list_rejects_missing_item() {
    let ctx = setup().await;
    let service = service_with(&ctx, Arc::new(StubSubtitleRunner));

    let err = service
        .list(ItemId::new(), None, None)
        .await
        .expect_err("must fail");
    assert!(matches!(err, SubtitleServiceError::ItemNotFound(_)));
}

#[tokio::test]
async fn list_degrades_to_sidecars_when_embedded_discovery_fails() {
    let ctx = setup().await;
    let media_dir = tempfile::tempdir().expect("tempdir");
    let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "Degrade.mkv").await;
    std::fs::write(media_dir.path().join("Degrade.srt"), b"cues").expect("write sidecar");

    struct FailingRunner;
    #[async_trait::async_trait]
    impl SubtitleRunner for FailingRunner {
        async fn discover_embedded(
            &self,
            _input: &Path,
        ) -> Result<Vec<ProbedSubtitleStream>, SubtitleError> {
            Err(SubtitleError::FfprobeNotFound("ffprobe".to_owned()))
        }
        async fn extract(
            &self,
            _input: &Path,
            _track_index: i64,
            _format: SubtitleFormat,
            _output: &Path,
        ) -> Result<(), SubtitleError> {
            unreachable!()
        }
        async fn extract_to_vtt(
            &self,
            _input: &Path,
            _track_index: i64,
            _output: &Path,
        ) -> Result<(), SubtitleError> {
            unreachable!()
        }
        async fn convert_to_vtt(&self, _input: &Path, _output: &Path) -> Result<(), SubtitleError> {
            unreachable!()
        }
    }

    let service = service_with(&ctx, Arc::new(FailingRunner));
    let rows = service
        .list(item_id, None, None)
        .await
        .expect("list must not fail");
    assert_eq!(rows.len(), 1, "sidecar must still be discovered");
    assert_eq!(rows[0].source, SubtitleSource::External);
}

#[tokio::test]
async fn serve_external_vtt_serves_source_without_invoking_ffmpeg() {
    let ctx = setup().await;
    let media_dir = tempfile::tempdir().expect("tempdir");
    let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "VttOnly.mkv").await;
    std::fs::write(media_dir.path().join("VttOnly.vtt"), b"WEBVTT\n\ncue").expect("write");

    let runner = RecordingSubtitleRunner::default();
    let service = service_with(&ctx, Arc::new(runner.clone()));
    let rows = service
        .list(item_id.clone(), None, None)
        .await
        .expect("list");
    let track = rows.iter().find(|r| r.format == "vtt").expect("vtt track");

    let served = service
        .serve(item_id, track.id.clone(), None, None)
        .await
        .expect("serve");

    assert_eq!(
        served.path,
        PathBuf::from(track.file_path.as_deref().expect("sidecar path"))
    );
    assert_eq!(runner.extract_calls(), 0);
    assert_eq!(
        runner.convert_calls(),
        0,
        "native VTT must not invoke ffmpeg"
    );
}

#[tokio::test]
async fn serve_srt_sidecar_converts_once_and_caches() {
    let ctx = setup().await;
    let media_dir = tempfile::tempdir().expect("tempdir");
    let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "SrtSide.mkv").await;
    let srt = media_dir.path().join("SrtSide.en.srt");
    std::fs::write(&srt, b"1\n00:00:01,000 --> 00:00:03,000\nHello world\n\n").expect("write");

    let runner = RecordingSubtitleRunner::default();
    let service = service_with(&ctx, Arc::new(runner.clone()));
    let rows = service
        .list(item_id.clone(), None, None)
        .await
        .expect("list");
    let track = rows.iter().find(|r| r.format == "srt").expect("srt track");

    let first = service
        .serve(item_id.clone(), track.id.clone(), None, None)
        .await
        .expect("first serve");
    let first_bytes = std::fs::read(&first.path).expect("read converted file");
    assert!(String::from_utf8_lossy(&first_bytes).contains("Hello world"));
    assert_eq!(
        runner.convert_calls(),
        0,
        "an SRT sidecar is converted natively — ffmpeg is not invoked"
    );

    let second = service
        .serve(item_id, track.id.clone(), None, None)
        .await
        .expect("second serve");
    assert_eq!(second.path, first.path, "cached conversion must be reused");
    assert_eq!(
        runner.convert_calls(),
        0,
        "converted track must not be re-converted on a second request"
    );
}

#[tokio::test]
async fn serve_embedded_track_extracts_once_then_serves() {
    let ctx = setup().await;
    let runner = RecordingSubtitleRunner::with_embedded(vec![ProbedSubtitleStream {
        track_index: 1,
        codec: Some("subrip".to_owned()),
        language: Some("eng".to_owned()),
        forced: false,
        is_default: true,
        ..Default::default()
    }]);
    let service = service_with(&ctx, Arc::new(runner.clone()));
    let item_id = insert_movie(&ctx, "embedded_serve").await;

    let rows = service
        .list(item_id.clone(), None, None)
        .await
        .expect("list");
    let track = &rows[0];

    let first = service
        .serve(item_id.clone(), track.id.clone(), None, None)
        .await
        .expect("first serve");
    assert_eq!(
        runner.extract_to_vtt_calls(),
        1,
        "embedded track is materialized in one extract_to_vtt pass"
    );
    assert_eq!(
        runner.convert_calls(),
        0,
        "the single-pass path must not run a separate conversion"
    );
    assert!(first.path.to_string_lossy().ends_with(".vtt"));

    let second = service
        .serve(item_id.clone(), track.id.clone(), None, None)
        .await
        .expect("second serve");
    assert_eq!(second.path, first.path);
    assert_eq!(
        runner.extract_to_vtt_calls(),
        1,
        "materialization must be skipped for an already-converted track"
    );

    // The row now records the converted WebVTT cache path.
    let rows = service.list(item_id, None, None).await.expect("list");
    assert!(
        rows[0].converted_path.is_some(),
        "converted path must be recorded"
    );
}

#[tokio::test]
async fn pre_extract_warms_embedded_text_tracks_in_the_background() {
    let ctx = setup().await;
    let runner = RecordingSubtitleRunner::with_embedded(vec![ProbedSubtitleStream {
        track_index: 1,
        codec: Some("subrip".to_owned()),
        language: Some("eng".to_owned()),
        forced: false,
        is_default: true,
        ..Default::default()
    }]);
    let service = SubtitleService::with_runner_and_cache_dir(
        ctx.pool.clone(),
        Arc::new(runner.clone()),
        ctx.cache.path().to_path_buf(),
    )
    .with_write_actor(ctx.handle.clone())
    .with_pre_extract(true);
    let item_id = insert_movie(&ctx, "warm").await;

    service
        .list(item_id.clone(), None, None)
        .await
        .expect("list");

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let rows = subtitle::find_by_media_item_id(&ctx.pool, item_id.clone())
            .await
            .expect("rows");
        if rows.iter().any(|r| r.converted_path.is_some()) {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            panic!("pre-extract did not warm the embedded track in time");
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        runner.extract_to_vtt_calls(),
        1,
        "the warm task must materialize the embedded track once"
    );
}

#[tokio::test]
async fn warm_pending_materializes_unconverted_embedded_rows() {
    let ctx = setup().await;
    let runner = RecordingSubtitleRunner::default();
    let service = SubtitleService::with_runner_and_cache_dir(
        ctx.pool.clone(),
        Arc::new(runner.clone()),
        ctx.cache.path().to_path_buf(),
    )
    .with_write_actor(ctx.handle.clone())
    .with_pre_extract(true);
    let item_id = insert_movie(&ctx, "warm_pending").await;

    subtitle::insert_or_ignore(
        &ctx.handle,
        &NewSubtitle {
            media_item_id: item_id.clone(),
            language: Some("eng".to_owned()),
            title: None,
            format: "srt".to_owned(),
            source: SubtitleSource::Embedded,
            forced: false,
            is_default: false,
            hearing_impaired: false,
            track_index: Some(1),
            file_path: None,
            converted_path: None,
            provider: None,
            provider_file_id: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("seed embedded row");

    let queued = service.warm_pending(10).await.expect("warm_pending");
    assert_eq!(queued, 1, "one item queued");

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let rows = subtitle::find_by_media_item_id(&ctx.pool, item_id.clone())
            .await
            .expect("rows");
        if rows.iter().any(|r| r.converted_path.is_some()) {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            panic!("warm_pending did not materialize in time");
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(runner.extract_to_vtt_calls(), 1);
}

#[tokio::test]
async fn concurrent_serve_of_one_embedded_track_materializes_once() {
    let ctx = setup().await;
    let runner = RecordingSubtitleRunner::with_embedded(vec![ProbedSubtitleStream {
        track_index: 1,
        codec: Some("subrip".to_owned()),
        language: Some("eng".to_owned()),
        forced: false,
        is_default: true,
        ..Default::default()
    }]);
    let service = service_with(&ctx, Arc::new(runner.clone()));
    let item_id = insert_movie(&ctx, "conc_serve").await;
    let rows = service
        .list(item_id.clone(), None, None)
        .await
        .expect("list");
    let track_id = rows[0].id.clone();

    let (a, b) = tokio::join!(
        service.serve(item_id.clone(), track_id.clone(), None, None),
        service.serve(item_id.clone(), track_id.clone(), None, None),
    );
    let a = a.expect("serve a");
    let b = b.expect("serve b");
    assert_eq!(a.path, b.path, "both serves return the same cache file");
    assert_eq!(
        runner.extract_to_vtt_calls(),
        1,
        "the per-track lock must serialize materialization to one pass"
    );
}

#[tokio::test]
async fn serve_embedded_webvtt_extracts_but_never_converts() {
    let ctx = setup().await;
    let runner = RecordingSubtitleRunner::with_embedded(vec![ProbedSubtitleStream {
        track_index: 1,
        codec: Some("webvtt".to_owned()),
        language: Some("eng".to_owned()),
        forced: false,
        is_default: true,
        ..Default::default()
    }]);
    let service = service_with(&ctx, Arc::new(runner.clone()));
    let item_id = insert_movie(&ctx, "embedded_vtt").await;

    let rows = service
        .list(item_id.clone(), None, None)
        .await
        .expect("list");
    let track = &rows[0];
    assert_eq!(track.format, "vtt");

    let served = service
        .serve(item_id, track.id.clone(), None, None)
        .await
        .expect("serve");

    assert_eq!(
        runner.extract_to_vtt_calls(),
        1,
        "embedded webvtt is materialized in one pass"
    );
    assert_eq!(
        runner.convert_calls(),
        0,
        "native VTT must not be converted"
    );
    assert!(served.path.to_string_lossy().ends_with(".vtt"));
}

#[tokio::test]
async fn serve_unsupported_format_returns_named_error_without_extraction() {
    let ctx = setup().await;
    let runner = RecordingSubtitleRunner::with_embedded(vec![ProbedSubtitleStream {
        track_index: 1,
        codec: Some("hdmv_pgs_subtitle".to_owned()),
        language: Some("eng".to_owned()),
        forced: false,
        is_default: false,
        ..Default::default()
    }]);
    let service = service_with(&ctx, Arc::new(runner.clone()));
    let item_id = insert_movie(&ctx, "pgs").await;

    let rows = service
        .list(item_id.clone(), None, None)
        .await
        .expect("list");
    assert_eq!(
        rows[0].format, "hdmv_pgs_subtitle",
        "unsupported codec is listed as-is"
    );

    let err = service
        .serve(item_id, rows[0].id.clone(), None, None)
        .await
        .expect_err("serve must fail");
    assert!(matches!(err, SubtitleServiceError::UnsupportedFormat(_)));
    assert_eq!(
        runner.extract_calls(),
        0,
        "no point extracting a bitmap track"
    );
}

#[tokio::test]
async fn serve_rejects_track_belonging_to_another_item() {
    let ctx = setup().await;
    let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
    let item_a = insert_movie(&ctx, "own_a").await;
    let item_b = insert_movie(&ctx, "own_b").await;

    // Seed a track row directly (list would need a real file path).
    let t = ctx.t;
    subtitle::insert_or_ignore(
        &ctx.handle,
        &NewSubtitle {
            media_item_id: item_a.clone(),
            language: None,
            title: None,
            format: "vtt".to_owned(),
            source: SubtitleSource::External,
            forced: false,
            is_default: false,
            hearing_impaired: false,
            track_index: None,
            file_path: Some("/tmp/whatever.vtt".to_owned()),
            converted_path: None,
            provider: None,
            provider_file_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert track");
    let rows = subtitle::find_by_media_item_id(&ctx.pool, item_a)
        .await
        .expect("rows");
    let track_id = rows[0].id.clone();

    let err = service
        .serve(item_b, track_id, None, None)
        .await
        .expect_err("must fail");
    assert!(matches!(err, SubtitleServiceError::TrackNotFound(_)));
}

#[tokio::test]
async fn serve_rejects_unknown_track() {
    let ctx = setup().await;
    let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
    let item_id = insert_movie(&ctx, "unknown_track").await;

    let err = service
        .serve(item_id, SubtitleId::new(), None, None)
        .await
        .expect_err("must fail");
    assert!(matches!(err, SubtitleServiceError::TrackNotFound(_)));
}

#[tokio::test]
async fn serve_rejects_missing_item() {
    let ctx = setup().await;
    let service = service_with(&ctx, Arc::new(StubSubtitleRunner));

    let err = service
        .serve(ItemId::new(), SubtitleId::new(), None, None)
        .await
        .expect_err("must fail");
    assert!(matches!(err, SubtitleServiceError::ItemNotFound(_)));
}

/// Episodes search on their show anchor (title/year, season/episode, show ids),
/// never the bare episode title — that starved provider results.
#[tokio::test]
async fn search_uses_the_show_anchor_for_episodes() {
    use mariner_db::models::media_metadata::NewMediaMetadata;
    use mariner_db::models::provider_id::{self, NewProviderId, ProviderIdEntity};
    use mariner_db::models::{tv_season, tv_show};
    use mariner_providers::subtitles::{RecordingSubtitleProvider, SubtitleGateway};

    let ctx = setup().await;
    let lib = test_support::seed_library(&ctx.handle, "SubAnchorLib", LibraryType::Tv, "").await;
    let show = test_support::insert_tv_show(
        &ctx.handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Example Title".to_owned(),
            provider_id: Some("tmdb-tv-48891".to_owned()),
            provider: Some("tmdb".to_owned()),
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert show");
    provider_id::upsert_many(
        &ctx.handle,
        &[
            NewProviderId {
                entity_type: ProviderIdEntity::Show,
                entity_id: show.id.to_string(),
                provider: "imdb".to_owned(),
                provider_key: "tt0108731".to_owned(),
            },
            NewProviderId {
                entity_type: ProviderIdEntity::Show,
                entity_id: show.id.to_string(),
                provider: "tmdb".to_owned(),
                provider_key: "tmdb-tv-48891".to_owned(),
            },
        ],
    )
    .await
    .expect("show provider ids");
    let season = test_support::insert_tv_season(
        &ctx.handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 2,
            provider_id: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert season");
    let item = media_item::insert(
        &ctx.handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/tv/bb99/S02E05.mkv".to_owned())
            .size(1)
            .mtime(ctx.t)
            .season_id(Some(season.id.clone()))
            .episode_number(Some(5))
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid episode"),
    )
    .await
    .expect("insert episode")
    .id;
    // The episode's own metadata row must NOT drive the provider query.
    test_support::insert_media_metadata(
        &ctx.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item.clone())
            .title("Children of the Forrest")
            .year(Some(2014))
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid metadata"),
    )
    .await
    .expect("insert metadata");

    let provider = Arc::new(RecordingSubtitleProvider::new());
    let gateway = SubtitleGateway::new().with_providers(vec![provider.clone()]);
    let service = service_with(&ctx, Arc::new(StubSubtitleRunner)).with_gateway(gateway);

    // The provider always reports NotFound; what matters is the captured query.
    let _ = service.search(item, None, None).await;
    let query = provider.last_query().expect("query recorded");
    assert_eq!(query.title.as_deref(), Some("Example Title"));
    assert_eq!(query.season, Some(2));
    assert_eq!(query.episode, Some(5));
    assert_eq!(query.imdb_id.as_deref(), Some("tt0108731"));
    assert_eq!(query.tmdb_id.as_deref(), Some("48891"));
}

/// A sidecar path is returned directly, an embedded text track is extracted to a
/// cached native file, and a bitmap track is rejected.
#[tokio::test]
async fn materialize_for_burn_sidecar_embedded_and_bitmap() {
    let ctx = setup().await;
    let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
    let media_dir = tempfile::tempdir().expect("tempdir");
    let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "Burn.mkv").await;

    let sidecar = media_dir.path().join("Burn.en.srt");
    std::fs::write(&sidecar, b"1\n00:00:01,000 --> 00:00:03,000\nhi\n\n").expect("write sidecar");
    let base = NewSubtitle {
        media_item_id: item_id.clone(),
        language: Some("eng".to_owned()),
        title: None,
        format: "srt".to_owned(),
        source: SubtitleSource::External,
        forced: false,
        is_default: false,
        hearing_impaired: false,
        track_index: None,
        file_path: Some(sidecar.to_string_lossy().into_owned()),
        converted_path: None,
        provider: None,
        provider_file_id: None,
        created_at: ctx.t,
        updated_at: ctx.t,
    };
    subtitle::insert_or_ignore(&ctx.handle, &base)
        .await
        .expect("sidecar row");
    subtitle::insert_or_ignore(
        &ctx.handle,
        &NewSubtitle {
            source: SubtitleSource::Embedded,
            track_index: Some(1),
            file_path: None,
            ..base.clone()
        },
    )
    .await
    .expect("embedded row");
    subtitle::insert_or_ignore(
        &ctx.handle,
        &NewSubtitle {
            format: "hdmv_pgs_subtitle".to_owned(),
            source: SubtitleSource::Embedded,
            track_index: Some(2),
            file_path: None,
            ..base.clone()
        },
    )
    .await
    .expect("bitmap row");

    let rows = subtitle::find_by_media_item_id(&ctx.pool, item_id.clone())
        .await
        .expect("rows");
    let external = rows
        .iter()
        .find(|r| r.source == SubtitleSource::External)
        .expect("external row")
        .id
        .clone();
    let embedded = rows
        .iter()
        .find(|r| r.source == SubtitleSource::Embedded && r.format == "srt")
        .expect("embedded row")
        .id
        .clone();
    let bitmap = rows
        .iter()
        .find(|r| r.format == "hdmv_pgs_subtitle")
        .expect("bitmap row")
        .id
        .clone();

    let path = service
        .materialize_for_burn(item_id.clone(), external)
        .await
        .expect("sidecar");
    assert_eq!(path, sidecar);

    let path = service
        .materialize_for_burn(item_id.clone(), embedded)
        .await
        .expect("embedded");
    assert!(
        path.to_string_lossy().ends_with("-native.srt"),
        "unexpected native path {path:?}"
    );
    assert!(path.exists(), "native file should be written");

    let err = service
        .materialize_for_burn(item_id, bitmap)
        .await
        .expect_err("bitmap must be rejected");
    assert!(matches!(err, SubtitleServiceError::UnsupportedFormat(_)));
}

/// `resolve_burn_in` returns embedded bitmap stream indices for PGS/database
/// tracks and materialized text files for text tracks, rejecting external
/// bitmap rows the same way the API's `burnable` flag does.
#[tokio::test]
async fn resolve_burn_in_selects_text_files_and_embedded_bitmap_streams() {
    let ctx = setup().await;
    let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
    let media_dir = tempfile::tempdir().expect("tempdir");
    let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "ResolveBurn.mkv").await;
    let sidecar = media_dir.path().join("ResolveBurn.en.srt");
    std::fs::write(&sidecar, b"1\n00:00:01,000 --> 00:00:03,000\nhi\n\n").expect("write sidecar");
    let base = NewSubtitle {
        media_item_id: item_id.clone(),
        language: Some("eng".to_owned()),
        title: None,
        format: "srt".to_owned(),
        source: SubtitleSource::External,
        forced: false,
        is_default: false,
        hearing_impaired: false,
        track_index: None,
        file_path: Some(sidecar.to_string_lossy().into_owned()),
        converted_path: None,
        provider: None,
        provider_file_id: None,
        created_at: ctx.t,
        updated_at: ctx.t,
    };
    subtitle::insert_or_ignore(&ctx.handle, &base)
        .await
        .expect("sidecar row");
    subtitle::insert_or_ignore(
        &ctx.handle,
        &NewSubtitle {
            format: "hdmv_pgs_subtitle".to_owned(),
            source: SubtitleSource::Embedded,
            track_index: Some(2),
            file_path: None,
            ..base.clone()
        },
    )
    .await
    .expect("embedded pgs row");
    subtitle::insert_or_ignore(
        &ctx.handle,
        &NewSubtitle {
            format: "dvd_subtitle".to_owned(),
            source: SubtitleSource::External,
            track_index: None,
            file_path: Some(
                media_dir
                    .path()
                    .join("movie.sub")
                    .to_string_lossy()
                    .into_owned(),
            ),
            ..base.clone()
        },
    )
    .await
    .expect("external bitmap row");

    let rows = subtitle::find_by_media_item_id(&ctx.pool, item_id.clone())
        .await
        .expect("rows");
    let sidecar_id = rows
        .iter()
        .find(|r| r.source == SubtitleSource::External && r.format == "srt")
        .expect("sidecar")
        .id
        .clone();
    let bitmap_id = rows
        .iter()
        .find(|r| r.format == "hdmv_pgs_subtitle")
        .expect("pgs")
        .id
        .clone();
    let external_bitmap_id = rows
        .iter()
        .find(|r| r.format == "dvd_subtitle")
        .expect("dvd")
        .id
        .clone();

    let resolved = service
        .resolve_burn_in(item_id.clone(), sidecar_id)
        .await
        .expect("text burn");
    assert_eq!(resolved, SubtitleBurnIn::Text(sidecar));

    let resolved = service
        .resolve_burn_in(item_id.clone(), bitmap_id)
        .await
        .expect("bitmap burn");
    assert_eq!(resolved, SubtitleBurnIn::EmbeddedBitmap { stream_index: 2 });

    let err = service
        .resolve_burn_in(item_id, external_bitmap_id)
        .await
        .expect_err("external bitmap is not burnable");
    assert!(matches!(err, SubtitleServiceError::UnsupportedFormat(_)));
}

/// Same 404 surface as a missing item.
#[tokio::test]
async fn list_rejects_ungranted_standard_user() {
    let ctx = setup().await;
    let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
    let item_id = insert_movie(&ctx, "ungranted_list").await;
    let user = test_support::seed_user(&ctx.handle, "std-subs", false).await;
    let err = service
        .list(item_id, None, Some((&user.id, false)))
        .await
        .expect_err("ungranted standard user must be rejected");
    assert!(matches!(err, SubtitleServiceError::ItemNotFound(_)));
}

#[tokio::test]
async fn serve_rejects_ungranted_standard_user() {
    let ctx = setup().await;
    let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
    let item_id = insert_movie(&ctx, "ungranted_serve").await;
    let user = test_support::seed_user(&ctx.handle, "std-serve", false).await;
    let err = service
        .serve(item_id, SubtitleId::new(), None, Some((&user.id, false)))
        .await
        .expect_err("ungranted standard user must be rejected");
    assert!(matches!(err, SubtitleServiceError::ItemNotFound(_)));
}

#[tokio::test]
async fn search_rejects_ungranted_standard_user() {
    use mariner_providers::subtitles::{RecordingSubtitleProvider, SubtitleGateway};
    let ctx = setup().await;
    let provider = Arc::new(RecordingSubtitleProvider::new());
    let gateway = SubtitleGateway::new().with_providers(vec![provider]);
    let service = service_with(&ctx, Arc::new(StubSubtitleRunner)).with_gateway(gateway);
    let item_id = insert_movie(&ctx, "ungranted_search").await;
    let user = test_support::seed_user(&ctx.handle, "std-search", false).await;
    let err = service
        .search(item_id, None, Some((&user.id, false)))
        .await
        .expect_err("ungranted standard user must be rejected");
    assert!(matches!(err, SubtitleServiceError::ItemNotFound(_)));
}

#[tokio::test]
async fn delete_removes_a_downloaded_track_and_its_file() {
    let ctx = setup().await;
    let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
    let media_dir = tempfile::tempdir().expect("tempdir");
    let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "Del.mkv").await;
    let file = ctx.cache.path().join("downloaded.srt");
    std::fs::write(&file, b"1\n00:00:01,000 --> 00:00:02,000\nhi\n\n").expect("write");
    subtitle::insert_or_ignore(
        &ctx.handle,
        &NewSubtitle {
            media_item_id: item_id.clone(),
            language: Some("en".to_owned()),
            title: Some("Some.Release".to_owned()),
            format: "srt".to_owned(),
            source: SubtitleSource::Downloaded,
            forced: false,
            is_default: false,
            hearing_impaired: false,
            track_index: None,
            file_path: Some(file.to_string_lossy().into_owned()),
            converted_path: None,
            provider: Some("subdl".to_owned()),
            provider_file_id: Some("1".to_owned()),
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert downloaded row");
    let track_id = subtitle::find_by_media_item_id(&ctx.pool, item_id.clone())
        .await
        .expect("rows")[0]
        .id
        .clone();

    service
        .delete(item_id.clone(), track_id, None, None)
        .await
        .expect("delete");
    assert!(
        subtitle::find_by_media_item_id(&ctx.pool, item_id)
            .await
            .expect("rows")
            .is_empty()
    );
    assert!(!file.exists(), "cached downloaded file removed");
}

/// Embedded/sidecar tracks belong to the probe/scanner and are not deletable here.
#[tokio::test]
async fn delete_rejects_non_downloaded_track() {
    let ctx = setup().await;
    let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
    let item_id = insert_movie(&ctx, "del_external").await;
    subtitle::insert_or_ignore(
        &ctx.handle,
        &NewSubtitle {
            media_item_id: item_id.clone(),
            language: Some("en".to_owned()),
            title: None,
            format: "srt".to_owned(),
            source: SubtitleSource::External,
            forced: false,
            is_default: false,
            hearing_impaired: false,
            track_index: None,
            file_path: Some("/movies/side.srt".to_owned()),
            converted_path: None,
            provider: None,
            provider_file_id: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert external row");
    let track_id = subtitle::find_by_media_item_id(&ctx.pool, item_id.clone())
        .await
        .expect("rows")[0]
        .id
        .clone();

    let err = service
        .delete(item_id, track_id, None, None)
        .await
        .expect_err("external track must not be deletable");
    assert!(matches!(err, SubtitleServiceError::NotDeletable(_)));
}
