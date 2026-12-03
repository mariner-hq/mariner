use super::*;

/// `forced`, `is_default` and `converted_path` stay at their defaults.
pub async fn seed_subtitle_embedded(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    item_id: &ItemId,
    language: &str,
    format: &str,
    track_index: i64,
) -> Subtitle {
    let now = now_secs();
    subtitle::insert_or_ignore(
        handle,
        &NewSubtitle {
            media_item_id: item_id.clone(),
            language: Some(language.to_owned()),
            title: None,
            format: format.to_owned(),
            source: SubtitleSource::Embedded,
            forced: false,
            is_default: false,
            hearing_impaired: false,
            track_index: Some(track_index),
            file_path: None,
            converted_path: None,
            provider: None,
            provider_file_id: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_subtitle_embedded: insert_or_ignore must succeed");

    // `insert_or_ignore` returns no row, so query back by (item, track_index).
    let rows = subtitle::find_by_media_item_id(pool, item_id.clone())
        .await
        .expect("seed_subtitle_embedded: find_by_media_item_id must succeed");
    rows.into_iter()
        .find(|s| s.track_index == Some(track_index))
        .expect("seed_subtitle_embedded: row must exist after insert")
}

/// `forced`, `is_default` and `converted_path` stay at their defaults.
pub async fn seed_subtitle_external(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    item_id: &ItemId,
    language: &str,
    format: &str,
    file_path: &str,
) -> Subtitle {
    let now = now_secs();
    let file_path_owned = file_path.to_owned();
    subtitle::insert_or_ignore(
        handle,
        &NewSubtitle {
            media_item_id: item_id.clone(),
            language: Some(language.to_owned()),
            title: None,
            format: format.to_owned(),
            source: SubtitleSource::External,
            forced: false,
            is_default: false,
            hearing_impaired: false,
            track_index: None,
            file_path: Some(file_path_owned.clone()),
            converted_path: None,
            provider: None,
            provider_file_id: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_subtitle_external: insert_or_ignore must succeed");

    // `insert_or_ignore` returns no row, so query back by (item, file_path).
    let rows = subtitle::find_by_media_item_id(pool, item_id.clone())
        .await
        .expect("seed_subtitle_external: find_by_media_item_id must succeed");
    rows.into_iter()
        .find(|s| s.file_path.as_deref() == Some(&file_path_owned))
        .expect("seed_subtitle_external: row must exist after insert")
}
