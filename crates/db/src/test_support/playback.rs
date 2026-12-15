use super::*;

/// `completed` stays `false`.
pub async fn seed_playback_state(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    user_id: &UserId,
    item_id: &ItemId,
    position_seconds: f64,
    duration_seconds: f64,
) -> PlaybackState {
    let now = now_secs();
    playback_state::upsert(
        pool,
        handle,
        &UpsertPlaybackState {
            user_id: user_id.clone(),
            media_item_id: item_id.clone(),
            position_seconds,
            duration_seconds,
            completed: false,
            preserve_completed: false,
            updated_at: now,
        },
    )
    .await
    .expect("seed_playback_state: upsert must succeed")
}

/// Idempotent: an already-favorited (user, item) pair returns the existing row.
pub async fn seed_user_favorite(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    user_id: &UserId,
    media_item_id: &ItemId,
) -> UserFavorite {
    favorite::add(pool, handle, user_id.clone(), media_item_id.clone())
        .await
        .expect("seed_user_favorite: add must succeed")
}
