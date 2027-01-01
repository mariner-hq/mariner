use crate::models::library::{Library, LibraryType};
use crate::models::media_item::{self, NewMediaItem};
use crate::test_support;
use crate::test_support::{now_secs, test_db};
use crate::{ItemId, LibraryId};
use mariner_media::test_support::write_fake_ffprobe;
use mariner_types::{ProbedAudioTrack, ProbedSubtitleTrack, ProbedTechnicalInfo};
use std::path::Path;

use super::*;

fn now() -> i64 {
    now_secs()
}

async fn insert_test_library(handle: &crate::write_actor::WriteActorHandle) -> Library {
    let t = now();
    test_support::seed_library(
        handle,
        &format!("test_lib_tech_{}", t),
        LibraryType::Movie,
        "",
    )
    .await
}

async fn insert_test_item(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: LibraryId,
    path: &str,
) -> ItemId {
    let t = now();
    media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(library_id)
            .path(path.to_owned())
            .size(1024)
            .mtime(t)
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert item")
    .id
}

/// A realistic probe result: video + two audio tracks + one subtitle track.
fn movie_probe() -> ProbedTechnicalInfo {
    ProbedTechnicalInfo {
        container: Some("matroska,webm".to_string()),
        video_codec: Some("h264".to_string()),
        audio_codec: Some("aac".to_string()),
        resolution_width: Some(1920),
        resolution_height: Some(1080),
        video_frame_rate: None,
        duration_seconds: Some(123.456),
        video_profile: Some("High".to_string()),
        video_pix_fmt: Some("yuv420p".to_string()),
        color_transfer: Some("bt709".to_string()),
        color_primaries: Some("bt709".to_string()),
        color_space: None,
        color_range: None,
        mastering_display: None,
        max_content_light_level: None,
        max_frame_average_light_level: None,
        dolby_vision_profile: None,
        dolby_vision_level: None,
        audio_channels: Some(2),
        audio_sample_rate: Some(48000),
        chapters: vec![],
        audio_tracks: vec![
            ProbedAudioTrack {
                track_index: 1,
                codec: Some("aac".to_string()),
                language: Some("eng".to_string()),
                channels: Some(2),
                ..Default::default()
            },
            ProbedAudioTrack {
                track_index: 2,
                codec: Some("ac3".to_string()),
                language: Some("fre".to_string()),
                channels: Some(6),
                ..Default::default()
            },
        ],
        subtitle_tracks: vec![ProbedSubtitleTrack {
            track_index: 3,
            codec: Some("subrip".to_string()),
            language: Some("eng".to_string()),
            ..Default::default()
        }],
    }
}

#[tokio::test]
async fn store_probe_result_populates_all_three_tables() {
    let db = test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item_id = insert_test_item(&db.handle, lib.id, "/media/movie.mkv").await;

    let info = store_probe_result(&pool, &db.handle, item_id.clone(), &movie_probe())
        .await
        .expect("store probe result");

    let stored = find_optional_by_media_item_id(&pool, item_id.clone())
        .await
        .expect("find summary")
        .expect("summary row exists");
    assert_eq!(stored.media_item_id, item_id);
    assert_eq!(stored.container.as_deref(), Some("matroska,webm"));
    assert_eq!(stored.video_codec.as_deref(), Some("h264"));
    assert_eq!(stored.audio_codec.as_deref(), Some("aac"));
    assert_eq!(stored.resolution_width, Some(1920));
    assert_eq!(stored.resolution_height, Some(1080));
    assert_eq!(stored.duration_seconds, Some(123.456));
    assert_eq!(stored.video_profile.as_deref(), Some("High"));
    assert_eq!(stored.video_pix_fmt.as_deref(), Some("yuv420p"));
    assert_eq!(stored.color_transfer.as_deref(), Some("bt709"));
    assert_eq!(stored.color_primaries.as_deref(), Some("bt709"));
    assert_eq!(stored.audio_channels, Some(2));
    assert_eq!(stored.audio_sample_rate, Some(48000));
    assert_eq!(stored.created_at, info.created_at);

    let audio = find_audio_tracks_by_media_item_id(&pool, item_id.clone())
        .await
        .expect("find audio tracks");
    assert_eq!(audio.len(), 2);
    assert_eq!(audio[0].media_item_id, item_id);
    assert_eq!(audio[0].track_index, 1);
    assert_eq!(audio[0].codec.as_deref(), Some("aac"));
    assert_eq!(audio[0].language.as_deref(), Some("eng"));
    assert_eq!(audio[0].channels, Some(2));
    assert_eq!(audio[1].track_index, 2);
    assert_eq!(audio[1].codec.as_deref(), Some("ac3"));
    assert_eq!(audio[1].language.as_deref(), Some("fre"));
    assert_eq!(audio[1].channels, Some(6));

    let subs = crate::models::subtitle::find_embedded_by_media_item_id(&pool, item_id)
        .await
        .expect("find subtitle tracks");
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0].track_index, Some(3));
    assert_eq!(subs[0].format, "srt");
    assert_eq!(subs[0].language.as_deref(), Some("eng"));
}

#[tokio::test]
async fn audio_only_file_round_trips_null_video_fields() {
    let db = test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item_id = insert_test_item(&db.handle, lib.id, "/music/track.flac").await;

    let probed = ProbedTechnicalInfo {
        container: Some("flac".to_string()),
        video_codec: None,
        audio_codec: Some("flac".to_string()),
        video_profile: None,
        video_pix_fmt: None,
        color_transfer: None,
        color_primaries: None,
        color_space: None,
        color_range: None,
        mastering_display: None,
        max_content_light_level: None,
        max_frame_average_light_level: None,
        dolby_vision_profile: None,
        dolby_vision_level: None,
        audio_channels: Some(2),
        audio_sample_rate: None,
        chapters: vec![],
        resolution_width: None,
        resolution_height: None,
        video_frame_rate: None,
        duration_seconds: Some(214.5),
        audio_tracks: vec![ProbedAudioTrack {
            track_index: 0,
            codec: Some("flac".to_string()),
            language: Some("eng".to_string()),
            channels: Some(2),
            ..Default::default()
        }],
        subtitle_tracks: vec![],
    };
    store_probe_result(&pool, &db.handle, item_id.clone(), &probed)
        .await
        .expect("store probe result");

    let stored = find_optional_by_media_item_id(&pool, item_id.clone())
        .await
        .expect("find summary")
        .expect("summary row exists");
    assert_eq!(stored.video_codec, None);
    assert_eq!(stored.audio_codec.as_deref(), Some("flac"));
    assert_eq!(stored.resolution_width, None);
    assert_eq!(stored.resolution_height, None);
    assert_eq!(stored.duration_seconds, Some(214.5));

    let audio = find_audio_tracks_by_media_item_id(&pool, item_id.clone())
        .await
        .expect("find audio tracks");
    assert_eq!(audio.len(), 1);
    assert_eq!(audio[0].codec.as_deref(), Some("flac"));
    assert!(
        crate::models::subtitle::find_embedded_by_media_item_id(&pool, item_id)
            .await
            .expect("find subtitle tracks")
            .is_empty()
    );
}

#[tokio::test]
async fn reprobing_updates_instead_of_duplicating_rows() {
    let db = test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item_id = insert_test_item(&db.handle, lib.id, "/media/movie.mkv").await;

    let first = store_probe_result(&pool, &db.handle, item_id.clone(), &movie_probe())
        .await
        .expect("first store");
    let first_created_at = first.created_at;

    // Re-probe: different container/codec/resolution, one audio track, no subtitles.
    let second_probe = ProbedTechnicalInfo {
        container: Some("mp4".to_string()),
        video_codec: Some("hevc".to_string()),
        audio_codec: Some("opus".to_string()),
        video_profile: None,
        video_pix_fmt: None,
        color_transfer: None,
        color_primaries: None,
        color_space: None,
        color_range: None,
        mastering_display: None,
        max_content_light_level: None,
        max_frame_average_light_level: None,
        dolby_vision_profile: None,
        dolby_vision_level: None,
        audio_channels: Some(2),
        audio_sample_rate: None,
        resolution_width: Some(3840),
        resolution_height: Some(2160),
        video_frame_rate: None,
        duration_seconds: Some(99.5),
        audio_tracks: vec![ProbedAudioTrack {
            track_index: 0,
            codec: Some("opus".to_string()),
            language: None,
            channels: Some(2),
            ..Default::default()
        }],
        subtitle_tracks: vec![],
        chapters: vec![],
    };
    let second = store_probe_result(&pool, &db.handle, item_id.clone(), &second_probe)
        .await
        .expect("second store");

    // Exactly one summary row: upserted in place, original created_at preserved.
    let stored = find_optional_by_media_item_id(&pool, item_id.clone())
        .await
        .expect("find summary")
        .expect("summary row exists");
    assert_eq!(stored.container.as_deref(), Some("mp4"));
    assert_eq!(stored.video_codec.as_deref(), Some("hevc"));
    assert_eq!(stored.resolution_width, Some(3840));
    assert_eq!(
        stored.created_at, first_created_at,
        "created_at must survive re-probe"
    );
    assert_eq!(stored.updated_at, second.updated_at);

    // Track rows replaced, not appended: one audio track, no subtitles.
    let audio = find_audio_tracks_by_media_item_id(&pool, item_id.clone())
        .await
        .expect("find audio tracks");
    assert_eq!(audio.len(), 1, "stale audio tracks must be replaced");
    assert_eq!(audio[0].track_index, 0);
    assert_eq!(audio[0].codec.as_deref(), Some("opus"));
    assert_eq!(audio[0].language, None);

    let subs = crate::models::subtitle::find_embedded_by_media_item_id(&pool, item_id)
        .await
        .expect("find subtitle tracks");
    assert!(subs.is_empty(), "stale subtitle tracks must be replaced");
}

#[tokio::test]
async fn find_optional_returns_none_for_unprobed_item() {
    let db = test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item_id = insert_test_item(&db.handle, lib.id, "/media/never-probed.mkv").await;

    let stored = find_optional_by_media_item_id(&pool, item_id.clone())
        .await
        .expect("find summary");
    assert!(stored.is_none(), "unprobed item must have no summary row");
}

#[tokio::test]
async fn find_for_items_batch_matches_per_item_reads_and_omits_absent_items() {
    let db = test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let probed_a = insert_test_item(&db.handle, lib.id.clone(), "/media/a.mkv").await;
    let probed_b = insert_test_item(&db.handle, lib.id.clone(), "/media/b.mkv").await;
    let unprobed = insert_test_item(&db.handle, lib.id, "/media/c.mkv").await;
    for item_id in [&probed_a, &probed_b] {
        store_probe_result(&pool, &db.handle, item_id.clone(), &movie_probe())
            .await
            .expect("store probe result");
    }

    // Include probed items, an item that exists but was never probed, and an
    // id that does not exist at all. Both absences simply drop out of the map.
    let missing = ItemId::new();
    let ids = vec![
        probed_a.clone(),
        probed_b.clone(),
        unprobed.clone(),
        missing.clone(),
    ];
    let batch = find_for_items_batch(&pool, &ids).await.expect("batch read");

    assert_eq!(batch.len(), 2, "only probed items have summary rows");
    for item_id in [&probed_a, &probed_b] {
        let per_item = find_optional_by_media_item_id(&pool, item_id.clone())
            .await
            .expect("find summary")
            .expect("probed item has a summary row");
        assert_eq!(
            batch.get(item_id),
            Some(&per_item),
            "batch row must match the per-item read"
        );
    }
    assert!(!batch.contains_key(&unprobed));
    assert!(!batch.contains_key(&missing));

    // Empty input issues no query and yields an empty map.
    assert!(
        find_for_items_batch(&pool, &[])
            .await
            .expect("empty batch")
            .is_empty()
    );
}

#[tokio::test]
async fn find_for_items_batch_chunks_ids_below_the_sqlite_parameter_limit() {
    let db = test_db().await;
    let pool = db.pool.clone();

    // More ids than one chunk (500). None of these exist, so the result is
    // empty — the point is that the read does not fail with "too many SQL
    // variables" at the 999-parameter ceiling.
    let ids: Vec<ItemId> = (0..1_001).map(|_| ItemId::new()).collect();
    let batch = find_for_items_batch(&pool, &ids)
        .await
        .expect("chunked batch read");
    assert!(batch.is_empty());
}

#[tokio::test]
async fn empty_probe_stores_summary_with_no_tracks() {
    let db = test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item_id = insert_test_item(&db.handle, lib.id, "/media/silent.mkv").await;

    // Probe with container/duration but zero audio and zero subtitle tracks.
    let probed = ProbedTechnicalInfo {
        container: Some("matroska,webm".to_string()),
        video_codec: Some("h264".to_string()),
        audio_codec: None,
        resolution_width: Some(1920),
        resolution_height: Some(1080),
        video_frame_rate: None,
        duration_seconds: Some(60.0),
        ..ProbedTechnicalInfo::default()
    };
    store_probe_result(&pool, &db.handle, item_id.clone(), &probed)
        .await
        .expect("store probe result");

    let stored = find_optional_by_media_item_id(&pool, item_id.clone())
        .await
        .expect("find summary")
        .expect("summary row exists");
    assert_eq!(stored.video_codec.as_deref(), Some("h264"));
    assert_eq!(stored.audio_codec, None);

    assert!(
        find_audio_tracks_by_media_item_id(&pool, item_id.clone())
            .await
            .expect("find audio tracks")
            .is_empty(),
        "no audio tracks"
    );
    assert!(
        crate::models::subtitle::find_embedded_by_media_item_id(&pool, item_id)
            .await
            .expect("find subtitle tracks")
            .is_empty(),
        "no subtitle tracks"
    );
}

// CASCADE: a deliberate exception to the RESTRICT-everywhere default.
#[tokio::test]
async fn deleting_media_item_cascades_technical_info_and_tracks() {
    let db = test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item_id = insert_test_item(&db.handle, lib.id, "/media/movie.mkv").await;

    store_probe_result(&pool, &db.handle, item_id.clone(), &movie_probe())
        .await
        .expect("store probe result");

    media_item::delete(&db.handle, item_id.clone())
        .await
        .expect("delete media item");

    assert!(
        find_optional_by_media_item_id(&pool, item_id.clone())
            .await
            .expect("find summary")
            .is_none(),
        "summary row must be cascade-deleted"
    );
    assert!(
        find_audio_tracks_by_media_item_id(&pool, item_id.clone())
            .await
            .expect("find audio tracks")
            .is_empty(),
        "audio tracks must be cascade-deleted"
    );
    assert!(
        crate::models::subtitle::find_embedded_by_media_item_id(&pool, item_id)
            .await
            .expect("find subtitle tracks")
            .is_empty(),
        "subtitle tracks must be cascade-deleted"
    );
}

#[tokio::test]
async fn probe_and_store_end_to_end_with_mocked_ffprobe() {
    let db = test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item_id = insert_test_item(&db.handle, lib.id, "/media/movie.mkv").await;

    let fixture = r#"{
      "streams": [
        {"index": 0, "codec_name": "h264", "codec_type": "video", "width": 1920, "height": 1080},
        {"index": 1, "codec_name": "aac", "codec_type": "audio", "channels": 2, "tags": {"language": "eng"}}
      ],
      "format": {"format_name": "matroska,webm", "duration": "123.456000"}
    }"#;
    let tmp = tempfile::tempdir().expect("tempdir");
    let fake = write_fake_ffprobe(tmp.path(), &format!("cat <<'EOF'\n{fixture}\nEOF"));

    let probed =
        mariner_media::probe::probe_file_with_ffprobe(&fake, Path::new("/media/movie.mkv"))
            .await
            .expect("probe with mocked ffprobe");

    store_probe_result(&pool, &db.handle, item_id.clone(), &probed)
        .await
        .expect("store probe result");

    let stored = find_optional_by_media_item_id(&pool, item_id.clone())
        .await
        .expect("find summary")
        .expect("summary row exists");
    assert_eq!(stored.container.as_deref(), Some("matroska,webm"));
    assert_eq!(stored.video_codec.as_deref(), Some("h264"));
    assert_eq!(stored.audio_codec.as_deref(), Some("aac"));
    assert_eq!(stored.resolution_width, Some(1920));
    assert_eq!(stored.resolution_height, Some(1080));
    assert_eq!(stored.duration_seconds, Some(123.456));

    let audio = find_audio_tracks_by_media_item_id(&pool, item_id.clone())
        .await
        .expect("find audio tracks");
    assert_eq!(audio.len(), 1);
    assert_eq!(audio[0].codec.as_deref(), Some("aac"));
    assert_eq!(audio[0].language.as_deref(), Some("eng"));

    let subs = crate::models::subtitle::find_embedded_by_media_item_id(&pool, item_id)
        .await
        .expect("find subtitle tracks");
    assert!(subs.is_empty());
}
